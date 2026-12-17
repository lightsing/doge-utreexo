//! Witness producer. Only the producer needs a full Utreexo forest.
use doge_utreexo_core::{protocol::*, *};
use doge_utreexo_driver::{Profile, encode_receipt_json};
use rustreexo::{mem_forest::MemForest, node_hash::BitcoinNodeHash as Leaf};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{BufReader, Cursor, Read},
    path::Path,
};
type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Producer {
    chain: Chain,
    coins: BTreeMap<Key, Coin>,
    forest: MemForest,
    state: State,
}
impl Producer {
    fn block(&mut self, raw: Vec<u8>) -> Res<(BlockWitness, u32)> {
        let raw = doge_utreexo::strip_auxpow(raw)?;
        let delta = changes(
            &raw,
            self.state.height + 1,
            self.state.tip,
            self.chain.bip34_height,
        )?;
        let mut spent = Vec::new();
        let mut removed = Vec::new();
        for key in delta.spends {
            let coin = self.coins.remove(&key).ok_or("unknown spent output")?;
            removed.push(coin.leaf(key));
            spent.push(coin);
        }
        let proof = self.forest.prove(&removed)?;
        let mut added = Vec::new();
        for (key, coin) in delta.creates {
            added.push(coin.leaf(key));
            self.coins.insert(
                key,
                Coin {
                    height: coin.height,
                    coinbase: coin.coinbase,
                    txout: coin.txout.to_vec(),
                },
            );
        }
        let siblings = proof
            .hashes
            .into_iter()
            .map(|h| match h {
                Leaf::Some(bytes) => Ok(bytes),
                _ => Err("unexpected empty proof hash"),
            })
            .collect::<Result<_>>()?;
        let witness = BlockWitness {
            raw,
            spent,
            targets: proof.targets,
            siblings,
        };
        let bound = self.state.advance(self.chain, &witness)?;
        self.forest.modify(&added, &removed)?;
        if !self
            .forest
            .get_roots()
            .iter()
            .map(|n| n.get_data())
            .eq(self.state.stump().roots)
            || self.coins.len() as u64 != self.state.live_utxos
        {
            return Err("full forest and stateless update differ".into());
        }
        Ok((witness, bound))
    }
}
fn prepare(
    mut source: impl Read,
    profile: Profile,
    out: &Path,
    batch: Option<usize>,
    skip: u32,
) -> Res<()> {
    let (end, tip) = profile.target();
    if batch == Some(0) || skip >= end {
        return Err("batch size and interval must be positive".into());
    }
    fs::create_dir(out)?;
    let chain = profile.chain();
    let mut host = Producer {
        chain,
        state: State::genesis(chain.genesis),
        coins: BTreeMap::new(),
        forest: MemForest::new(),
    };
    let mut blocks = Vec::new();
    let mut bytes = 0usize;
    let mut bip30_safe_until = NO_BIP30_MATCH;
    let mut chunk = 0u32;
    let mut before = host.state.clone();
    for h in 0..=end {
        let mut prefix = [0u8; 8];
        source.read_exact(&mut prefix)?;
        let size = u32::from_le_bytes(prefix[4..].try_into()?) as usize;
        if prefix[..4] != h.to_le_bytes() || !(81..=8_000_000).contains(&size) {
            return Err("invalid archive record".into());
        }
        let mut raw = vec![0; size];
        source.read_exact(&mut raw)?;
        if h == 0 {
            if display(double(&raw[..80])) != chain.genesis {
                return Err("wrong genesis".into());
            }
            continue;
        }
        let (w, bound) = host.block(raw).map_err(|e| format!("height {h}: {e}"))?;
        if h <= skip {
            if h == skip {
                before = host.state.clone();
            }
            continue;
        }
        bip30_safe_until = bip30_safe_until.min(bound);
        blocks.push(w);
        bytes += size;
        let cut = batch.map_or(blocks.len() >= 128 || bytes >= 65536, |n| blocks.len() >= n);
        if h == end || cut {
            let witness = Witness {
                chain,
                before: before.clone(),
                blocks: std::mem::take(&mut blocks),
            };
            let receipt = Receipt {
                chain,
                before,
                after: host.state.clone(),
                bip30_safe_until,
            };
            receipt.check_range()?;
            bip30_safe_until = NO_BIP30_MATCH;
            let data = encode(&witness);
            fs::write(out.join(format!("{chunk:08}.witness")), &data)?;
            fs::write(
                out.join(format!("{chunk:08}.receipt.json")),
                encode_receipt_json(&receipt)?,
            )?;
            println!(
                "chunk={chunk} blocks={} range={}..={} witness_bytes={}",
                witness.blocks.len(),
                receipt.before.height + 1,
                h,
                data.len()
            );
            before = host.state.clone();
            chunk += 1;
            bytes = 0;
        }
    }
    if host.state.tip != tip {
        return Err("wrong terminal block hash".into());
    }
    fs::write(out.join("count"), chunk.to_string())?;
    println!(
        "height={end} tip={} live_utxos={} num_leaves={} peaks={} chunks={chunk}",
        hex::encode(tip),
        host.state.live_utxos,
        host.state.num_leaves,
        host.state.roots.len()
    );
    Ok(())
}

fn main() -> Res<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let (file, name, dir, rest) =
        match args.as_slice() {
            [cmd, file, name, out, rest @ ..] if cmd == "prepare" => (Some(file), name, out, rest),
            [name, out, rest @ ..] => (None, name, out, rest),
            _ => return Err(
                "usage: [prepare ARCHIVE] PROFILE NEW_DIR [--blocks-per-proof N] [--after HEIGHT]"
                    .into(),
            ),
        };
    let profile = Profile::from_name(name)?;
    let (mut batch, mut after) = (None, None);
    for args in rest.chunks(2) {
        match args {
            [flag, n] if flag == "--blocks-per-proof" && batch.is_none() => {
                batch = Some(n.parse()?)
            }
            [flag, n] if flag == "--after" && after.is_none() => after = Some(n.parse()?),
            _ => return Err("invalid option".into()),
        }
    }
    let dir = Path::new(dir);
    let skip = after.unwrap_or(0);
    if let Some(file) = file {
        prepare(
            BufReader::new(fs::File::open(file)?),
            profile,
            dir,
            batch,
            skip,
        )
    } else {
        if profile.target().0 > 168 {
            return Err("use prepare with an archive for this height".into());
        }
        let blocks = Cursor::new(include_bytes!("../../../fixtures/mainnet-0-168.bin"));
        prepare(blocks, profile, dir, batch, skip)
    }
}
