//! Checkpoint-relative UTXO reconstruction. This does not judge chain validity.
mod node;
pub mod protocol;
#[cfg(not(target_os = "zkvm"))]
use hex_literal::hex;
use node::Node;
use planchet_consensus::{BlockRef, DecodeLimits};
use rustreexo::{node_hash::BitcoinNodeHash as Leaf, proof::Proof, stump::Stump};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Key = (Hash, u32);

pub type Hash = [u8; 32];
pub type Result<T> = std::result::Result<T, &'static str>;
#[cfg(not(target_os = "zkvm"))]
pub const HEIGHT: u32 = 1_034_383;
// Display order. The consensus constant is NOT the hash of block HEIGHT.
#[cfg(not(target_os = "zkvm"))]
pub const CORE_BIP34: Hash =
    hex!("80d1364201e5df97e696c03bdd24dc885e8617b9de51e453c10a4f629b1e797a");
#[cfg(not(target_os = "zkvm"))]
pub const ANCHOR: Hash = hex!("251f53c3e66f122347b7667c45aaadfffb52c2a05b8c80edcce68450b639f7f6");
#[cfg(not(target_os = "zkvm"))]
pub const GENESIS: Hash = hex!("1a91e3dace36e2be3bf030a65679fe821aa1d6ef92e7c9902eb318182c355691");
#[cfg(not(target_os = "zkvm"))]
pub const DEMO: Hash = hex!("82bc68038f6034c0596b6e313729793a887fded6e92a31fbdf70863f89d9bea2");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chain {
    pub genesis: Hash,
    pub bip34_height: u32,
}

#[cfg(not(target_os = "zkvm"))]
impl Chain {
    pub const MAINNET: Self = Self {
        genesis: GENESIS,
        bip34_height: HEIGHT,
    };
}

pub fn hash(b: &[u8]) -> Hash {
    // Use the SDK syscall even when Planchet enables sha2's force-soft.
    #[cfg(all(target_os = "zkvm", feature = "openvm"))]
    {
        openvm_sha2::Sha256::digest(b)
    }
    #[cfg(not(all(target_os = "zkvm", feature = "openvm")))]
    {
        use sha2::Digest;
        sha2::Sha256::digest(b).into()
    }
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
    let mut preimage = Vec::with_capacity(53 + txout.len());
    preimage.extend_from_slice(b"doge-coin/v1");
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
    pub chain: Chain,
    pub before: State,
    pub after: State,
    /// Exclusive upper bound for the BIP30 argument. Scan coinbases in
    /// (before.height, after.height] strictly below activation. Take the least
    /// minimally encoded height above activation, or NO_BIP30_MATCH.
    /// Joins take the minimum and
    /// require after.height below it. A partial interval cannot establish
    /// safety for descendants without the rest of the verified history.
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
pub struct BlockWitness {
    pub raw: Vec<u8>,
    /// Preimages in transaction input order, excluding in-block spends.
    pub spent: Vec<Coin>,
    pub targets: Vec<u64>,
    pub siblings: Vec<Hash>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Witness {
    pub chain: Chain,
    pub before: State,
    pub blocks: Vec<BlockWitness>,
}

/// One past the largest signed Core height. Neutral element for interval minima.
pub const NO_BIP30_MATCH: u32 = 1 << 31;

/// Parse a minimal positive Core height prefix, ignoring the rest of the script.
pub fn bip30_candidate(s: &[u8], bip34_height: u32) -> Option<u32> {
    let h = match *s.first()? {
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
    };
    (h > bip34_height).then_some(h)
}

type CreatedOutput<'a> = (Key, Coin<&'a [u8]>);

pub struct Changes<'a> {
    pub bip30_safe_until: u32,
    pub tip: Hash,
    pub spends: Vec<Key>,
    pub creates: std::iter::Flatten<std::vec::IntoIter<Option<CreatedOutput<'a>>>>,
}

pub fn unspendable(script: &[u8]) -> bool {
    script.first() == Some(&0x6a) || script.len() > 10_000
}

/// Derive the ordered delta from the authenticated body. The caller selects
/// a consensus-accepted tip. No script, PoW or txid absence check here.
pub fn changes(raw: &[u8], height: u32, parent: Hash, bip34_height: u32) -> Result<Changes<'_>> {
    let block =
        BlockRef::decode_exact(raw, DecodeLimits::default()).map_err(|_| "block encoding")?;
    if raw[4..36] != display(parent) {
        return Err("wrong parent");
    }
    let tip = display(double(&raw[..80]));
    let mut ids = Vec::new();
    let mut bip30_safe_until = NO_BIP30_MATCH;
    let mut pending = BTreeMap::new();
    let mut spends = Vec::new();
    let mut creates = Vec::new();
    for (i, tx) in block.transactions().enumerate() {
        let id = double(tx.bytes());
        ids.push(id);
        if tx.is_coinbase() != (i == 0) {
            return Err("wrong coinbase position");
        }
        if i == 0 {
            if (1..bip34_height).contains(&height) {
                let input = tx.inputs().next().ok_or("missing coinbase input")?;
                bip30_safe_until =
                    bip30_candidate(input.script_sig(), bip34_height).unwrap_or(NO_BIP30_MATCH);
            }
        } else {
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
                    txout: out.bytes(),
                },
            )));
        }
    }
    if merkle(ids)? != raw[36..68] {
        return Err("wrong merkle root");
    }
    Ok(Changes {
        bip30_safe_until,
        tip,
        spends,
        creates: creates.into_iter().flatten(),
    })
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
    pub fn advance(&mut self, chain: Chain, block: &BlockWitness) -> Result<u32> {
        self.check(chain.genesis)?;
        self.advance_checked(
            chain,
            &block.raw,
            &block.spent,
            block.targets.clone(),
            &block.siblings,
        )
    }

    fn advance_checked(
        &mut self,
        chain: Chain,
        raw: &[u8],
        spent: &[Coin],
        targets: Vec<u64>,
        siblings: &[Hash],
    ) -> Result<u32> {
        let height = self.height.checked_add(1).ok_or("height overflow")?;
        let delta = changes(raw, height, self.tip, chain.bip34_height)?;
        let n = delta.spends.len();
        if n != spent.len()
            || n != targets.len()
            || (n == 0 && !siblings.is_empty())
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
        let added: Vec<_> = delta.creates.map(|(k, c)| Node(c.leaf(k))).collect();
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

pub fn execute(w: Witness) -> Result<Receipt> {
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
            &block.raw,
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
