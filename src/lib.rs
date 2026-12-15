//! Checkpoint-relative UTXO reconstruction. This does not judge chain validity.
pub mod protocol;
use hex_literal::hex;
use planchet_consensus::{BlockRef, DecodeLimits};
use rustreexo::{node_hash::BitcoinNodeHash as Leaf, proof::Proof, stump::Stump};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};
pub type Key = (Hash, u32);

pub type Hash = [u8; 32];
pub type Result<T> = std::result::Result<T, &'static str>;
pub const HEIGHT: u32 = 1_034_383;
// Display order. The consensus constant is NOT the hash of block HEIGHT.
pub const CORE_BIP34: Hash =
    hex!("80d1364201e5df97e696c03bdd24dc885e8617b9de51e453c10a4f629b1e797a");
pub const ANCHOR: Hash = hex!("251f53c3e66f122347b7667c45aaadfffb52c2a05b8c80edcce68450b639f7f6");
pub const GENESIS: Hash = hex!("1a91e3dace36e2be3bf030a65679fe821aa1d6ef92e7c9902eb318182c355691");
pub const DEMO: Hash = hex!("82bc68038f6034c0596b6e313729793a887fded6e92a31fbdf70863f89d9bea2");

#[cfg(not(all(target_os = "zkvm", feature = "risc0")))]
pub fn hash(b: &[u8]) -> Hash {
    #[cfg(all(target_os = "zkvm", feature = "openvm"))]
    {
        openvm_sha2::Sha256::digest(b)
    }
    #[cfg(not(all(target_os = "zkvm", feature = "openvm")))]
    {
        sha2::Sha256::digest(b).into()
    }
}
// Planchet enables sha2's force-soft feature. Call the guest SHA syscall
// through the SDK so Cargo feature unification cannot turn it off.
#[cfg(all(target_os = "zkvm", feature = "risc0"))]
pub fn hash(b: &[u8]) -> Hash {
    use risc0_zkvm::sha::{Impl, Sha256};
    Impl::hash_bytes(b).as_bytes().try_into().unwrap()
}

pub fn double(b: &[u8]) -> Hash {
    hash(&hash(b))
}
pub fn display(mut h: Hash) -> Hash {
    h.reverse();
    h
}

fn merkle(mut layer: Vec<Hash>) -> Result<Hash> {
    while layer.len() > 1 {
        let count = layer.len();
        for i in 0..count.div_ceil(2) {
            let a = layer[2 * i];
            let b = layer[(2 * i + 1).min(count - 1)];
            if 2 * i + 1 < count && a == b {
                return Err("mutated merkle tree");
            }
            let mut pair = [0; 64];
            pair[..32].copy_from_slice(&a);
            pair[32..].copy_from_slice(&b);
            layer[i] = double(&pair);
        }
        layer.truncate(count.div_ceil(2));
    }
    layer.pop().ok_or("empty block")
}

pub fn coin_leaf(key: Key, height: u32, coinbase: bool, txout: &[u8]) -> Hash {
    let mut preimage = b"doge-coin/v1".to_vec();
    preimage.extend(key.0);
    preimage.extend(key.1.to_le_bytes());
    preimage.extend(height.to_le_bytes());
    preimage.push(coinbase as u8);
    preimage.extend(txout);
    hash(&preimage)
}

/// The compact Utreexo stump and chain endpoint. A missing peak represents
/// a completely spent tree. Append count and live output count are distinct.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub height: u32,
    pub tip: Hash,
    pub num_leaves: u64,
    pub live_utxos: u64,
    pub roots: Vec<Option<Hash>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub before: State,
    pub after: State,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Coin {
    pub height: u32,
    pub coinbase: bool,
    pub txout: Vec<u8>,
}

impl Coin {
    pub fn leaf(&self, key: Key) -> Leaf {
        coin_leaf(key, self.height, self.coinbase, &self.txout).into()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockWitness {
    pub raw: Vec<u8>,
    /// Preimages in transaction input order, excluding in-block spends.
    pub spent: Vec<Coin>,
    pub targets: Vec<u64>,
    pub siblings: Vec<Hash>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Witness {
    pub before: State,
    pub blocks: Vec<BlockWitness>,
}

pub struct Changes {
    pub tip: Hash,
    pub spends: Vec<Key>,
    pub creates: Vec<(Key, Coin)>,
}

pub fn unspendable(script: &[u8]) -> bool {
    script.first() == Some(&0x6a) || script.len() > 10_000
}

/// Derive the ordered delta from the authenticated body. The caller selects
/// a consensus-accepted tip. No script, PoW or txid absence check here.
pub fn changes(raw: &[u8], height: u32, parent: Hash) -> Result<Changes> {
    let block =
        BlockRef::decode_exact(raw, DecodeLimits::default()).map_err(|_| "block encoding")?;
    if raw[4..36] != display(parent) {
        return Err("wrong parent");
    }
    let tip = display(double(&raw[..80]));
    let ids: Vec<_> = block.transactions().map(|tx| double(tx.bytes())).collect();
    if merkle(ids.clone())? != raw[36..68] {
        return Err("wrong merkle root");
    }
    let mut pending = BTreeMap::new();
    let mut spends = Vec::new();
    let mut creates = Vec::new();
    for (i, (tx, id)) in block.transactions().zip(ids).enumerate() {
        if i != 0 {
            for input in tx.inputs() {
                let key = (input.previous_txid().to_wire_bytes(), input.vout());
                if let Some(pos) = pending.remove(&key) {
                    creates[pos] = None;
                } else {
                    spends.push(key);
                }
            }
        }
        for (vout, out) in tx.outputs().enumerate() {
            if unspendable(out.script_pubkey()) {
                continue;
            }
            let key = (id, vout as u32);
            pending.insert(key, creates.len());
            creates.push(Some((
                key,
                Coin {
                    height,
                    coinbase: i == 0,
                    txout: out.bytes().to_vec(),
                },
            )));
        }
    }
    Ok(Changes {
        tip,
        spends,
        creates: creates.into_iter().flatten().collect(),
    })
}

impl State {
    pub fn genesis() -> Self {
        Self {
            height: 0,
            tip: GENESIS,
            num_leaves: 0,
            live_utxos: 0,
            roots: vec![],
        }
    }
    pub fn check(&self) -> Result<()> {
        if self.num_leaves >= 1u64 << 63
            || self.roots.len() != self.num_leaves.count_ones() as usize
            || self.live_utxos > self.num_leaves
            || (self.live_utxos == 0) != self.roots.iter().all(Option::is_none)
            || (self.height == 0 && self != &Self::genesis())
        {
            return Err("malformed stump");
        }
        Ok(())
    }
    pub fn stump(&self) -> Stump {
        Stump {
            leaves: self.num_leaves,
            roots: self
                .roots
                .iter()
                .map(|r| r.map_or(Leaf::Empty, Leaf::from))
                .collect(),
        }
    }
    pub fn advance(&mut self, block: &BlockWitness) -> Result<()> {
        self.check()?;
        let height = self.height.checked_add(1).ok_or("height overflow")?;
        let delta = changes(&block.raw, height, self.tip)?;
        let n = delta.spends.len();
        if n != block.spent.len()
            || n != block.targets.len()
            || (n == 0 && !block.siblings.is_empty())
            || block.targets.iter().collect::<BTreeSet<_>>().len() != n
        {
            return Err("wrong spend witness shape");
        }
        let removed: Vec<_> = delta
            .spends
            .iter()
            .zip(&block.spent)
            .map(|(&k, c)| c.leaf(k))
            .collect();
        let added: Vec<_> = delta.creates.iter().map(|(k, c)| c.leaf(*k)).collect();
        let proof = Proof::new(
            block.targets.clone(),
            block.siblings.iter().copied().map(Leaf::from).collect(),
        );
        let parent = self.stump();
        if n != 0
            && !parent
                .verify(&proof, &removed)
                .map_err(|_| "invalid spend proof")?
        {
            return Err("invalid spend proof");
        }
        let next = parent
            .modify(&added, &removed, &proof)
            .map_err(|_| "invalid forest update")?;
        let live_utxos = self
            .live_utxos
            .checked_sub(n as u64)
            .and_then(|x| x.checked_add(added.len() as u64))
            .ok_or("live count overflow")?;
        *self = Self::from_stump(height, delta.tip, live_utxos, next)?;
        Ok(())
    }

    pub fn from_stump(height: u32, tip: Hash, live_utxos: u64, stump: Stump) -> Result<Self> {
        let roots = stump
            .roots
            .into_iter()
            .map(|h| match h {
                Leaf::Some(b) => Ok(Some(b)),
                Leaf::Empty => Ok(None),
                Leaf::Placeholder => Err("unresolved peak"),
            })
            .collect::<Result<_>>()?;
        let state = Self {
            height,
            tip,
            num_leaves: stump.leaves,
            live_utxos,
            roots,
        };
        state.check()?;
        Ok(state)
    }
}

pub fn execute(w: Witness) -> Result<Receipt> {
    if w.blocks.is_empty() {
        return Err("empty block batch");
    }
    let mut after = w.before.clone();
    for block in &w.blocks {
        after.advance(block)?;
    }
    Ok(Receipt {
        before: w.before,
        after,
    })
}

#[cfg(test)]
mod tests;
