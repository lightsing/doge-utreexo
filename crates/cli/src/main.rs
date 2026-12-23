//! Witness producer. Only the producer needs a full Utreexo forest.
#[cfg(feature = "history")]
mod history;
mod pipeline;
mod rpc;
use doge_utreexo_core::{protocol::*, *};
use doge_utreexo_driver::{Profile, encode_receipt_json};
use pipeline::Prover;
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
    #[cfg(feature = "history")]
    archive: Option<history::Archive>,
}
impl Producer {
    fn new(chain: Chain, path: Option<&Path>, skip: u32) -> Res<Self> {
        #[cfg(feature = "history")]
        let (archive, state) = match path {
            Some(dir) => {
                let (db, state) = history::Archive::open(dir, chain, skip)
                    .map_err(|e| e as Box<dyn std::error::Error>)?;
                (Some(db), state)
            }
            None => (None, State::genesis(chain.genesis)),
        };
        #[cfg(not(feature = "history"))]
        let state = {
            let _ = skip;
            if path.is_some() {
                return Err("--forest-db requires --features history".into());
            }
            State::genesis(chain.genesis)
        };
        Ok(Self {
            chain,
            state,
            coins: BTreeMap::new(),
            forest: MemForest::new(),
            #[cfg(feature = "history")]
            archive,
        })
    }

    fn block(&mut self, raw: Vec<u8>) -> Res<(BlockWitness, u32)> {
        let raw = doge_utreexo::strip_auxpow(raw)?;
        #[cfg(feature = "history")]
        if let Some(db) = &self.archive {
            return db
                .block(self.chain, &mut self.state, raw)
                .map_err(|e| e as _);
        }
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
#[derive(Default)]
struct BatchPolicy {
    blocks: Option<usize>,
    max_bytes: Option<usize>,
    archive_every: Option<u32>,
}

struct Batch {
    witness: Witness,
    bound: u32,
    payload: usize,
    chunk: u32,
}

impl Batch {
    fn new(chain: Chain, before: State) -> Self {
        Self {
            witness: Witness {
                chain,
                before,
                blocks: Vec::new(),
            },
            bound: NO_BIP30_MATCH,
            payload: 0,
            chunk: 0,
        }
    }

    // Postcard encodes a struct field by field and a Vec as a varint
    // count followed by its elements. Include count growth at 128, etc.
    fn projected_bytes(&self, next: usize) -> usize {
        encode(&(
            self.witness.chain,
            &self.witness.before,
            self.witness.blocks.len() + 1,
        ))
        .len()
            + self.payload
            + next
    }

    fn flush(&mut self, out: &Path, after: &State) -> Res<()> {
        let receipt = Receipt {
            chain: self.witness.chain,
            before: self.witness.before.clone(),
            after: after.clone(),
            bip30_safe_until: self.bound,
        };
        receipt.check_range()?;
        let data = encode(&self.witness);
        let chunk = self.chunk;
        fs::write(out.join(format!("{chunk:08}.witness")), &data)?;
        fs::write(
            out.join(format!("{chunk:08}.receipt.json")),
            encode_receipt_json(&receipt)?,
        )?;
        println!(
            "chunk={chunk} blocks={} range={}..={} witness_bytes={}",
            self.witness.blocks.len(),
            receipt.before.height + 1,
            after.height,
            data.len()
        );
        self.witness.blocks.clear();
        self.witness.before = after.clone();
        self.bound = NO_BIP30_MATCH;
        self.payload = 0;
        self.chunk += 1;
        Ok(())
    }
}

fn archive_block(source: &mut impl Read, h: u32) -> Res<Vec<u8>> {
    let mut prefix = [0u8; 8];
    source.read_exact(&mut prefix)?;
    let size = u32::from_le_bytes(prefix[4..].try_into()?) as usize;
    if prefix[..4] != h.to_le_bytes() || !(81..=8_000_000).contains(&size) {
        return Err("invalid archive record".into());
    }
    let mut raw = vec![0; size];
    source.read_exact(&mut raw)?;
    Ok(raw)
}

fn prepare(
    mut next: impl FnMut(u32) -> Res<Vec<u8>>,
    mut host: Producer,
    profile: Profile,
    out: &Path,
    policy: BatchPolicy,
    skip: u32,
    prover: Option<std::process::Command>,
) -> Res<()> {
    let (end, tip) = profile.target();
    fs::create_dir(out)?;
    if let Some(n) = policy.archive_every {
        fs::write(out.join("archive-every"), n.to_string())?;
    }
    let mut prover = prover.map(Prover::start).transpose()?;
    let max_bytes = policy
        .max_bytes
        .or(policy.archive_every.map(|_| 30_000_000));
    let chain = profile.chain();
    let mut batch = Batch::new(chain, host.state.clone());
    let mut raw_bytes = 0usize;
    // The source has checked the checkpoint. Its first raw block extends it.
    for h in host.state.height + 1..=end {
        // A failed setup or invalid prefix should also stop a long --after replay.
        if h.is_multiple_of(32)
            && let Some(p) = &mut prover
        {
            p.check()?;
        }
        let raw = next(h)?;
        let size = raw.len();
        if h == end && display(double(&raw[..80])) != tip {
            return Err("wrong terminal block hash".into());
        }
        // The block updates the forest before its serialized size is known.
        // Save the boundary state in case it starts a new batch.
        let prior = max_bytes.filter(|_| h > skip).map(|_| host.state.clone());
        let (w, bound) = host.block(raw).map_err(|e| format!("height {h}: {e}"))?;
        if h <= skip {
            if h == skip {
                batch.witness.before = host.state.clone();
            }
            continue;
        }
        if let (Some(limit), Some(before)) = (max_bytes, prior) {
            let bytes = encode(&w).len();
            let mut projected = batch.projected_bytes(bytes);
            if !batch.witness.blocks.is_empty() && projected > limit {
                batch.flush(out, &before)?;
                projected = batch.projected_bytes(bytes);
            }
            if projected > limit {
                return Err(
                    format!("height {h}: single block witness exceeds {limit} bytes").into(),
                );
            }
            batch.payload += bytes;
        }
        batch.bound = batch.bound.min(bound);
        batch.witness.blocks.push(w);
        raw_bytes += size;
        let full = match (policy.blocks, max_bytes) {
            (Some(n), _) => batch.witness.blocks.len() >= n,
            (None, None) => batch.witness.blocks.len() >= 128 || raw_bytes >= 65536,
            (None, Some(_)) => false,
        };
        let aligned = policy.archive_every.is_some_and(|n| h.is_multiple_of(n));
        if full || h == end || aligned {
            batch.flush(out, &host.state)?;
            raw_bytes = 0;
            if aligned
                && h != end
                && let Some(p) = &mut prover
            {
                p.ready(batch.chunk)?;
            }
        }
    }
    if host.state.tip != tip {
        return Err("wrong terminal block hash".into());
    }
    // The GPU can still be many leaves behind at this point.
    drop(host.coins);
    drop(host.forest);
    #[cfg(feature = "history")]
    drop(host.archive);
    fs::write(out.join("count.part"), batch.chunk.to_string())?;
    fs::rename(out.join("count.part"), out.join("count"))?;
    if let Some(mut p) = prover {
        p.ready(batch.chunk)?;
        p.finish()?;
    }
    println!(
        "height={end} tip={} live_utxos={} num_leaves={} peaks={} chunks={}",
        hex::encode(tip),
        host.state.live_utxos,
        host.state.num_leaves,
        host.state.roots.len(),
        batch.chunk
    );
    Ok(())
}

fn main() -> Res<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if let [cmd, rest @ ..] = args.as_slice()
        && cmd == "snapshot"
    {
        #[cfg(feature = "history")]
        return history::snapshot(rest).map_err(|e| e as _);
        #[cfg(not(feature = "history"))]
        {
            let _ = rest;
            return Err("snapshot requires --features history".into());
        }
    }
    if let [cmd, dir, height, hashes @ ..] = args.as_slice()
        && cmd == "forest-proof"
    {
        #[cfg(feature = "history")]
        return history::proof(Path::new(dir), height.parse()?, hashes).map_err(|e| e as _);
        #[cfg(not(feature = "history"))]
        {
            let _ = (dir, height, hashes);
            return Err("forest-proof requires --features history".into());
        }
    }
    const USAGE: &str = "usage: [prepare ARCHIVE | prepare-rpc] PROFILE NEW_DIR \
        [--blocks-per-proof N] [--archive-every N] [--max-witness-mb MB | --max-witness-bytes B] \
        [--after HEIGHT] [--forest-db DIR] [--rpc-batch N] [--rpc-workers N] \
        [--prove BIN --archive DIR --output NEW_DIR [--prefix DIR]]";
    let (rpc, file, name, dir, rest) = match args.as_slice() {
        [cmd, file, name, out, rest @ ..] if cmd == "prepare" => {
            (false, Some(file), name, out, rest)
        }
        [cmd, name, out, rest @ ..] if cmd == "prepare-rpc" => (true, None, name, out, rest),
        [name, out, rest @ ..] if !matches!(name.as_str(), "prepare" | "prepare-rpc") => {
            (false, None, name, out, rest)
        }
        _ => return Err(USAGE.into()),
    };
    let profile = Profile::from_name(name)?;
    let mut batch = BatchPolicy::default();
    let mut after = None;
    let mut forest_db = None;
    let mut pipeline = pipeline::Options::default();
    let mut rpc_batch = None;
    let mut workers = None;
    for args in rest.chunks(2) {
        match args {
            [flag, n] if flag == "--blocks-per-proof" && batch.blocks.is_none() => {
                batch.blocks = Some(n.parse()?)
            }
            [flag, n] if flag == "--archive-every" && batch.archive_every.is_none() => {
                batch.archive_every = Some(n.parse()?)
            }
            [flag, n] if flag == "--max-witness-mb" && batch.max_bytes.is_none() => {
                batch.max_bytes = Some(
                    n.parse::<usize>()?
                        .checked_mul(1_000_000)
                        .ok_or("witness limit overflow")?,
                )
            }
            [flag, n] if flag == "--max-witness-bytes" && batch.max_bytes.is_none() => {
                batch.max_bytes = Some(n.parse()?)
            }
            [flag, v] if flag == "--forest-db" && forest_db.is_none() => {
                forest_db = Some(Path::new(v))
            }
            [flag, n] if flag == "--after" && after.is_none() => after = Some(n.parse()?),
            [flag, n] if rpc && flag == "--rpc-batch" && rpc_batch.is_none() => {
                rpc_batch = Some(n.parse()?)
            }
            [flag, n] if rpc && flag == "--rpc-workers" && workers.is_none() => {
                workers = Some(n.parse()?)
            }
            [flag, v] if rpc && flag == "--prove" && pipeline.prover.is_none() => {
                pipeline.prover = Some(v)
            }
            [flag, v] if rpc && flag == "--archive" && pipeline.archive.is_none() => {
                pipeline.archive = Some(v)
            }
            [flag, v] if rpc && flag == "--output" && pipeline.output.is_none() => {
                pipeline.output = Some(v)
            }
            [flag, v] if rpc && flag == "--prefix" && pipeline.prefix.is_none() => {
                pipeline.prefix = Some(v)
            }
            _ => return Err("invalid option".into()),
        }
    }
    let dir = Path::new(dir);
    let skip = after.unwrap_or(0);
    if batch.blocks == Some(0) || batch.max_bytes == Some(0) || skip >= profile.target().0 {
        return Err("batch size and interval must be positive".into());
    }
    if batch.archive_every.is_some_and(|n| !n.is_power_of_two()) {
        return Err("--archive-every must be a positive power of two".into());
    }
    if dir.try_exists()? || forest_db == Some(dir) {
        return Err("use a new input directory distinct from the forest database".into());
    }
    if rpc {
        batch.archive_every.get_or_insert(1024);
        let cmd = pipeline.command(name, dir, skip)?;
        if skip > 0
            && let Some(path) = forest_db
            && !path.try_exists()?
        {
            return Err("RPC resume needs an existing --forest-db at --after height".into());
        }
        if forest_db.is_some()
            && [pipeline.archive, pipeline.output, pipeline.prefix]
                .into_iter()
                .flatten()
                .any(|path| Some(Path::new(path)) == forest_db)
        {
            return Err("use a separate forest database directory".into());
        }
        let host = Producer::new(profile.chain(), forest_db, skip)?;
        let mut blocks = rpc::Blocks::new(
            profile,
            &host.state,
            rpc_batch.unwrap_or(32),
            workers.unwrap_or(3),
        )?;
        prepare(|_| blocks.block(), host, profile, dir, batch, skip, cmd)
    } else {
        let mut source: Box<dyn Read> = if let Some(file) = file {
            Box::new(BufReader::new(fs::File::open(file)?))
        } else {
            if profile.target().0 > 168 {
                return Err("use prepare or prepare-rpc for this height".into());
            }
            Box::new(Cursor::new(include_bytes!(
                "../../../fixtures/mainnet-0-168.bin"
            )))
        };
        let host = Producer::new(profile.chain(), forest_db, skip)?;
        for h in 0..host.state.height {
            archive_block(&mut source, h)?;
        }
        let checkpoint = archive_block(&mut source, host.state.height)?;
        if display(double(&checkpoint[..80])) != host.state.tip {
            return Err("wrong genesis or forest checkpoint".into());
        }
        prepare(
            |h| archive_block(&mut source, h),
            host,
            profile,
            dir,
            batch,
            skip,
            None,
        )
    }
}
