//! Optional host-only forest archive. The coin set, cursor and forest are
//! committed together. Only the forest needs historical versions.
use doge_utreexo_core::{protocol::*, *};
use forest_store::node_hash::BitcoinNodeHash as Leaf;
use libmdbx::{
    Database, DatabaseOptions, Mode, NoWriteMap, ReadWriteOptions, TableFlags, WriteFlags,
};
use rustreexo_mdbx::Result as Res;
use rustreexo_mdbx::{block_hash, with_block, with_forest_at};
use std::path::Path;

mod snapshot;

pub fn snapshot(args: &[String]) -> rustreexo_mdbx::Result<()> {
    snapshot::run(args)
}

const COINS: &str = "coins";
const HEAD: &str = "head";
const STATE: &[u8] = b"state-v1";

pub(super) struct Archive(Database<NoWriteMap>);

fn database(path: &Path, mode: Mode) -> Res<Database<NoWriteMap>> {
    Ok(Database::open_with_options(
        path,
        DatabaseOptions {
            mode,
            max_tables: Some(4),
            ..Default::default()
        },
    )?)
}

fn roots(nodes: Vec<Leaf>) -> Result<Vec<Option<Hash>>> {
    nodes
        .into_iter()
        .map(|node| match node {
            Leaf::Some(hash) => Ok(Some(hash)),
            Leaf::Empty => Ok(None),
            Leaf::Placeholder => Err("invalid root"),
        })
        .collect()
}

fn hash(node: Leaf) -> Result<Hash> {
    match node {
        Leaf::Some(bytes) => Ok(bytes),
        _ => Err("unexpected empty proof hash"),
    }
}

fn read_head(txn: &libmdbx::Transaction<'_, libmdbx::RO, NoWriteMap>) -> Res<(Chain, State)> {
    let head = txn.open_table(Some(HEAD))?;
    let data = txn
        .get::<std::borrow::Cow<[u8]>>(&head, STATE)?
        .ok_or("missing forest head")?;
    // The v1 head contains at most 63 optional 32-byte roots.
    if data.len() > 4096 {
        return Err("oversize forest head".into());
    }
    let (chain, state): (Chain, State) = decode(&data)?;
    state.check(chain.genesis)?;
    let height = u64::from(state.height);
    let coins = txn.open_table(Some(COINS))?;
    if block_hash(txn, height)? != state.tip
        || txn.table_stat(&coins)?.entries() as u64 != state.live_utxos
        || !with_forest_at(txn, height, |f| {
            Ok(f.leaves == state.num_leaves && roots(f.root_hashes()?)? == state.roots)
        })?
    {
        return Err("inconsistent forest head".into());
    }
    Ok((chain, state))
}

impl Archive {
    pub fn open(path: &Path, chain: Chain, skip: u32) -> Res<(Self, State)> {
        let resume = path.try_exists()?;
        if !resume {
            std::fs::create_dir(path)?;
        } else if !path.join("mdbx.dat").is_file() {
            return Err("expected a new directory or an existing forest database".into());
        }
        let db = database(
            path,
            Mode::ReadWrite(ReadWriteOptions {
                // Sparse mapping. Actual files grow on demand.
                max_size: Some(1 << 40),
                ..Default::default()
            }),
        )?;
        let state = if resume {
            let txn = db.begin_ro_txn()?;
            let (stored, state) = read_head(&txn)?;
            if stored != chain || state.height != skip {
                return Err(format!(
                    "forest requires the same chain and --after {}",
                    state.height
                )
                .into());
            }
            state
        } else {
            let state = State::genesis(chain.genesis);
            let mut txn = db.begin_rw_txn()?;
            with_block(&mut txn, 0, chain.genesis, |_| Ok(()))?;
            txn.create_table(Some(COINS), TableFlags::empty())?;
            let head = txn.create_table(Some(HEAD), TableFlags::empty())?;
            txn.put(&head, STATE, encode(&(chain, &state)), WriteFlags::empty())?;
            txn.commit()?;
            state
        };
        Ok((Self(db), state))
    }

    pub fn block(&self, chain: Chain, state: &mut State, raw: Vec<u8>) -> Res<(BlockWitness, u32)> {
        let height = state.height + 1;
        let delta = changes(&raw, height, state.tip, chain.bip34_height)?;
        let mut txn = self.0.begin_rw_txn()?;
        let mut spent = Vec::with_capacity(delta.spends.len());
        let mut removed = Vec::with_capacity(delta.spends.len());
        let mut added = Vec::with_capacity(delta.creates_len);
        let count = {
            let coins = txn.open_table(Some(COINS))?;
            for key in delta.spends {
                let k = encode(&key);
                let bytes = txn
                    .get::<Vec<u8>>(&coins, &k)?
                    .ok_or("unknown spent output")?;
                let coin: Coin = decode(&bytes)?;
                removed.push(Leaf::from(coin_leaf(
                    key,
                    coin.height,
                    coin.coinbase,
                    &coin.txout,
                )));
                spent.push(coin);
                txn.del(&coins, k, None)?;
            }
            for (key, coin) in delta.creates {
                added.push(Leaf::from(coin_leaf(
                    key,
                    coin.height,
                    coin.coinbase,
                    coin.txout,
                )));
                txn.put(
                    &coins,
                    encode(&key),
                    encode(&coin),
                    WriteFlags::NO_OVERWRITE,
                )?;
            }
            txn.table_stat(&coins)?.entries() as u64
        };
        let mut after = state.clone();
        let result = with_block(&mut txn, u64::from(height), delta.tip, |forest| {
            let proof = forest.prove(&removed)?;
            let witness = BlockWitness {
                raw,
                spent,
                targets: proof.targets,
                siblings: proof.hashes.into_iter().map(hash).collect::<Result<_>>()?,
            };
            let bound = after.advance(chain, &witness)?;
            forest.modify(&added, &removed)?;
            if after.num_leaves != forest.leaves
                || after.live_utxos != count
                || after.roots != roots(forest.root_hashes()?)?
            {
                return Err("full forest and stateless update differ".into());
            }
            Ok((witness, bound))
        })?;
        let head = txn.open_table(Some(HEAD))?;
        txn.put(&head, STATE, encode(&(chain, &after)), WriteFlags::empty())?;
        txn.commit()?;
        *state = after;
        Ok(result)
    }
}

pub fn proof(dir: &Path, height: u32, hashes: &[String]) -> Res<()> {
    let db = database(dir, Mode::ReadOnly)?;
    let txn = db.begin_ro_txn()?;
    let leaves = hashes
        .iter()
        .map(|s| {
            let mut bytes = [0; 32];
            hex::decode_to_slice(s, &mut bytes)?;
            Ok(Leaf::from(bytes))
        })
        .collect::<Res<Vec<_>>>()?;
    let h = u64::from(height);
    let tip = block_hash(&txn, h)?;
    let output = with_forest_at(&txn, h, |forest| {
        let proof = forest.prove(&leaves)?;
        let peaks = forest.root_hashes()?;
        if !proof
            .verify(&leaves, &peaks, forest.leaves)
            .map_err(|_| "invalid historical proof")?
        {
            return Err("proof does not match historical roots".into());
        }
        let roots: Vec<_> = roots(peaks)?
            .into_iter()
            .map(|root| root.map(hex::encode))
            .collect();
        let siblings = proof
            .hashes
            .into_iter()
            .map(|n| hash(n).map(hex::encode))
            .collect::<Result<Vec<_>>>()?;
        Ok(serde_json::json!({
            "height": height, "tip": hex::encode(tip), "num_leaves": forest.leaves,
            "roots": roots, "leaves": hashes, "targets": proof.targets, "siblings": siblings
        }))
    })?;
    println!("{output}");
    Ok(())
}
