//! Checkpoint-relative UTXO reconstruction. This does not judge chain validity.
mod node;
pub mod protocol;
use node::Node;
use planchet_consensus::{DecodeLimits, TxRef, compact_size::decode_compact_size};
use rustreexo::{node_hash::BitcoinNodeHash as Leaf, proof::Proof, stump::Stump};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Key = (Hash, u32);

pub type Hash = [u8; 32];
pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chain {
    pub genesis: Hash,
    pub bip34_height: u32,
}

// Use the OpenVM SDK even when Planchet enables sha2's force-soft.
// SP1 patches sha2 to use its own SHA-256 syscalls.
#[cfg(all(target_os = "zkvm", feature = "openvm"))]
use openvm_sha2::Sha256;
#[cfg(not(all(target_os = "zkvm", feature = "openvm")))]
use sha2::{Digest, Sha256};

struct Hasher(Sha256);

impl Hasher {
    fn new() -> Self {
        Self(Sha256::new())
    }

    fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    fn finalize(self) -> Hash {
        self.0.finalize().into()
    }
}

pub fn hash(b: &[u8]) -> Hash {
    Sha256::digest(b).into()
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
    let mut prefix = [0u8; 53];
    prefix[..12].copy_from_slice(b"doge-coin/v1");
    prefix[12..44].copy_from_slice(&key.0);
    prefix[44..48].copy_from_slice(&key.1.to_le_bytes());
    prefix[48..52].copy_from_slice(&height.to_le_bytes());
    prefix[52] = u8::from(coinbase);

    let mut hasher = Hasher::new();
    hasher.update(&prefix);
    hasher.update(txout);
    hasher.finalize()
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
    pub chain: Chain,
    pub before: State,
    pub after: State,
    /// Exclusive upper bound for the BIP30 argument. Scan coinbases in
    /// (before.height, after.height] strictly below activation. Take the least
    /// minimally encoded height above activation, or NO_BIP30_MATCH.
    /// Joins take the minimum without rejecting intervals that extend past it;
    /// callers decide whether `after.height < bip30_safe_until` suffices.
    pub bip30_safe_until: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Coin<T = Vec<u8>> {
    pub height: u32,
    pub coinbase: bool,
    pub txout: T,
}

impl<T: AsRef<[u8]>> Coin<T> {
    pub fn leaf(&self, key: Key) -> Leaf {
        coin_leaf(key, self.height, self.coinbase, self.txout.as_ref()).into()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockWitness<T = Vec<u8>> {
    /// Unmodified 80-byte child header followed directly by CompactSize count and legacy transactions.
    pub raw: T,
    /// Preimages in transaction input order, excluding in-block spends.
    pub spent: Vec<Coin<T>>,
    pub targets: Vec<u64>,
    pub siblings: Vec<Hash>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Witness<T = Vec<u8>> {
    pub chain: Chain,
    pub before: State,
    pub blocks: Vec<BlockWitness<T>>,
}

/// One past the largest signed Core height. Neutral element for interval minima.
pub const NO_BIP30_MATCH: u32 = 1 << 31;

/// Parse a minimal positive Core height prefix, ignoring the rest of the script.
fn height_prefix(s: &[u8]) -> Option<u32> {
    Some(match *s.first()? {
        op @ 0x51..=0x60 => u32::from(op - 0x50),
        n @ 1..=4 => {
            let n = usize::from(n);
            let b = s.get(1..=n)?;
            if b[n - 1] & 0x80 != 0
                || (n == 1 && b[0] <= 16)
                || (n > 1 && b[n - 1] == 0 && b[n - 2] < 0x80)
            {
                return None;
            }
            let mut le = [0; 4];
            le[..n].copy_from_slice(b);
            u32::from_le_bytes(le)
        }
        _ => return None,
    })
}

pub fn bip30_candidate(s: &[u8], bip34_height: u32) -> Option<u32> {
    height_prefix(s).filter(|&h| h > bip34_height)
}

type CreatedOutput<'a> = (Key, Coin<&'a [u8]>);

pub struct Changes<'a> {
    pub bip30_safe_until: u32,
    pub tip: Hash,
    pub spends: Vec<Key>,
    pub creates_len: usize,
    pub creates: std::iter::Flatten<std::vec::IntoIter<Option<CreatedOutput<'a>>>>,
}

pub fn block_limits() -> DecodeLimits {
    DecodeLimits {
        max_outputs: 1_000_000,
        ..DecodeLimits::default()
    }
}

pub fn unspendable(script: &[u8]) -> bool {
    script.first() == Some(&0x6a) || script.len() > 10_000
}

/// Derive the ordered delta from the authenticated body. The caller selects
/// a consensus-accepted tip. No script execution, PoW or txid absence check here.
pub fn changes(raw: &[u8], height: u32, parent: Hash, bip34_height: u32) -> Result<Changes<'_>> {
    let limits = block_limits();
    if !(80..=limits.max_block_bytes).contains(&raw.len()) {
        return Err("block encoding");
    }
    let (count, prefix) = decode_compact_size(&raw[80..], limits.max_block_txs as u64)
        .map_err(|_| "block encoding")?;
    let tx_count = count as usize;
    let mut body = &raw[80 + prefix..];
    // Match Planchet's minimum legacy transaction size before allocating.
    if tx_count == 0 || tx_count > body.len() / 51 {
        return Err("block encoding");
    }
    if raw[4..36] != display(parent) {
        return Err("wrong parent");
    }
    let tip = display(double(&raw[..80]));
    let mut ids = Vec::with_capacity(tx_count);
    let mut bip30_safe_until = NO_BIP30_MATCH;
    let mut pending = BTreeMap::new();
    let mut spends = Vec::with_capacity(tx_count.saturating_sub(1));
    let mut creates = Vec::with_capacity(tx_count);
    let mut creates_len = 0usize;
    for i in 0..tx_count {
        let (tx, consumed) = TxRef::decode_prefix(body, limits).map_err(|_| "block encoding")?;
        body = &body[consumed..];
        let id = double(tx.bytes());
        ids.push(id);
        if tx.is_coinbase() != (i == 0) {
            return Err("wrong coinbase position");
        }
        if i == 0 {
            let input = tx.inputs().next().ok_or("missing coinbase input")?;
            if height >= bip34_height {
                if height_prefix(input.script_sig()) != Some(height) {
                    return Err("bad coinbase height");
                }
            } else if height != 0 {
                bip30_safe_until =
                    bip30_candidate(input.script_sig(), bip34_height).unwrap_or(NO_BIP30_MATCH);
            }
        } else {
            for input in tx.inputs() {
                let key = (input.previous_txid().to_wire_bytes(), input.vout());
                if let Some(pos) = pending.remove(&key) {
                    creates[pos] = None;
                    creates_len -= 1;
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
                    txout: out.bytes(),
                },
            )));
            creates_len += 1;
        }
    }
    if !body.is_empty() {
        return Err("block encoding");
    }
    if merkle(ids)? != raw[36..68] {
        return Err("wrong merkle root");
    }
    Ok(Changes {
        bip30_safe_until,
        tip,
        spends,
        creates_len,
        creates: creates.into_iter().flatten(),
    })
}

fn valid_target(target: u64, num_leaves: u64) -> bool {
    let row = target.leading_ones();
    row < 63 && (target & ((1u64 << (63 - row)) - 1)) < (num_leaves >> row)
}

fn has_duplicates(targets: &[u64]) -> bool {
    if targets.len() <= 16 {
        return targets
            .iter()
            .enumerate()
            .any(|(i, t)| targets[..i].contains(t));
    }
    let mut sorted = targets.to_vec();
    sorted.sort_unstable();
    sorted.windows(2).any(|w| w[0] == w[1])
}

impl State {
    pub fn genesis(genesis: Hash) -> Self {
        Self {
            height: 0,
            tip: genesis,
            num_leaves: 0,
            live_utxos: 0,
            roots: vec![],
        }
    }
    // Stump::modify matches old peaks by hash. Only empty peaks may repeat.
    pub fn check(&self, genesis: Hash) -> Result<()> {
        if self.num_leaves >= 1u64 << 63
            || self.roots.len() != self.num_leaves.count_ones() as usize
            || self.live_utxos > self.num_leaves
            || (self.live_utxos == 0) != self.roots.iter().all(Option::is_none)
            || self
                .roots
                .iter()
                .enumerate()
                .any(|(i, r)| r.is_some() && self.roots[..i].contains(r))
            || (self.height == 0 && self != &Self::genesis(genesis))
        {
            return Err("malformed stump");
        }
        Ok(())
    }
    pub fn stump(&self) -> Stump {
        self.stump_with(|h| h)
    }
    fn stump_with<H: rustreexo::node_hash::AccumulatorHash>(
        &self,
        wrap: impl Fn(Leaf) -> H,
    ) -> Stump<H> {
        Stump {
            leaves: self.num_leaves,
            roots: self
                .roots
                .iter()
                .map(|r| wrap(r.map_or(Leaf::Empty, Leaf::from)))
                .collect(),
        }
    }
    /// Apply one block and return its individual BIP30 bound.
    pub fn advance<T: AsRef<[u8]>>(
        &mut self,
        chain: Chain,
        block: &BlockWitness<T>,
    ) -> Result<u32> {
        self.check(chain.genesis)?;
        self.advance_checked(
            chain,
            block.raw.as_ref(),
            &block.spent,
            block.targets.clone(),
            &block.siblings,
        )
    }

    fn advance_checked<T: AsRef<[u8]>>(
        &mut self,
        chain: Chain,
        raw: &[u8],
        spent: &[Coin<T>],
        targets: Vec<u64>,
        siblings: &[Hash],
    ) -> Result<u32> {
        let height = self.height.checked_add(1).ok_or("height overflow")?;
        let delta = changes(raw, height, self.tip, chain.bip34_height)?;
        let n = delta.spends.len();
        if n != spent.len()
            || n != targets.len()
            || (n == 0 && !siblings.is_empty())
            || targets.iter().any(|&t| !valid_target(t, self.num_leaves))
            || has_duplicates(&targets)
        {
            return Err("wrong spend witness shape");
        }
        let removed: Vec<_> = delta
            .spends
            .iter()
            .zip(spent)
            .map(|(&k, c)| Node(c.leaf(k)))
            .collect();
        let mut added = Vec::with_capacity(delta.creates_len);
        added.extend(delta.creates.map(|(k, c)| Node(c.leaf(k))));
        let proof = Proof::new_with_hash(
            targets,
            siblings.iter().copied().map(|h| Node(h.into())).collect(),
        );
        // rustreexo recomputes the old peaks during deletion and rejects
        // any that cannot be matched one-to-one against the parent.
        let next = self
            .stump_with(Node)
            .modify(&added, &removed, &proof)
            .map_err(|_| "invalid forest update")?;
        let live_utxos = self
            .live_utxos
            .checked_sub(n as u64)
            .and_then(|x| x.checked_add(added.len() as u64))
            .ok_or("live count overflow")?;
        *self = Self::from_stump_with(chain, height, delta.tip, live_utxos, next, |h| h.0)?;
        Ok(delta.bip30_safe_until)
    }

    pub fn from_stump(
        chain: Chain,
        height: u32,
        tip: Hash,
        live_utxos: u64,
        stump: Stump,
    ) -> Result<Self> {
        Self::from_stump_with(chain, height, tip, live_utxos, stump, |h| h)
    }
    fn from_stump_with<H: rustreexo::node_hash::AccumulatorHash>(
        chain: Chain,
        height: u32,
        tip: Hash,
        live_utxos: u64,
        stump: Stump<H>,
        unwrap: impl Fn(H) -> Leaf,
    ) -> Result<Self> {
        let roots = stump
            .roots
            .into_iter()
            .map(|h| match unwrap(h) {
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
        state.check(chain.genesis)?;
        Ok(state)
    }
}

pub fn execute<T: AsRef<[u8]>>(w: Witness<T>) -> Result<Receipt> {
    if w.blocks.is_empty() {
        return Err("empty block batch");
    }
    let chain = w.chain;
    w.before.check(chain.genesis)?;
    let mut after = w.before.clone();
    let mut bip30_safe_until = NO_BIP30_MATCH;
    for block in w.blocks {
        bip30_safe_until = bip30_safe_until.min(after.advance_checked(
            chain,
            block.raw.as_ref(),
            &block.spent,
            block.targets,
            &block.siblings,
        )?);
    }
    let receipt = Receipt {
        chain,
        before: w.before,
        after,
        bip30_safe_until,
    };
    receipt.check_interval()?;
    Ok(receipt)
}

#[cfg(test)]
mod tests;
