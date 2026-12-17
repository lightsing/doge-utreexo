//! A proof attests a contiguous interval. Batch boundaries and the eventual
//! final checkpoint do not affect the digest of a reusable intermediate proof.
#[cfg(not(target_os = "zkvm"))]
use crate::{ANCHOR, Chain, DEMO, HEIGHT, State};
use crate::{Hash, NO_BIP30_MATCH, Receipt, Result, Witness, execute, hash};
#[cfg(not(target_os = "zkvm"))]
use hex_literal::hex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[cfg(not(target_os = "zkvm"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Demo,
    Pair,
    Nested,
    Spend,
    Mainnet,
    Custom(Chain, u32, Hash),
}

#[cfg(not(target_os = "zkvm"))]
impl Profile {
    pub fn chain(self) -> Chain {
        match self {
            Self::Custom(chain, ..) => chain,
            _ => Chain::MAINNET,
        }
    }
    pub fn target(self) -> (u32, Hash) {
        match self {
            Self::Demo => (1, DEMO),
            Self::Pair => (
                2,
                hex!("ea5380659e02a68c073369e502125c634b2fb0aaf351b9360c673368c4f20c96"),
            ),
            Self::Nested => (
                4,
                hex!("df363f95151d8c38b1cf0ee8375d571c9a869d9e37489ba058982ace19bcdee4"),
            ),
            Self::Spend => (
                168,
                hex!("7b1768277085d9bfe7e7aacd40f7bc3ecdb03c45114579ef009990d22f332095"),
            ),
            Self::Mainnet => (HEIGHT, ANCHOR),
            Self::Custom(_, h, id) => (h, id),
        }
    }
    pub fn from_name(name: &str) -> Result<Self> {
        match name {
            "demo" => Ok(Self::Demo),
            "pair" => Ok(Self::Pair),
            "nested" => Ok(Self::Nested),
            "spend" => Ok(Self::Spend),
            "mainnet" => Ok(Self::Mainnet),
            _ => {
                let (chain, name) = if let Some((params, target)) = name.split_once('/') {
                    let (genesis, activation) = params
                        .split_once(':')
                        .ok_or("expected GENESIS:BIP34_HEIGHT")?;
                    let genesis = hex::decode(genesis)
                        .map_err(|_| "invalid genesis")?
                        .try_into()
                        .map_err(|_| "wrong genesis length")?;
                    let bip34_height = activation
                        .parse()
                        .map_err(|_| "invalid activation height")?;
                    if bip34_height >= NO_BIP30_MATCH {
                        return Err("invalid activation height");
                    }
                    (
                        Chain {
                            genesis,
                            bip34_height,
                        },
                        target,
                    )
                } else {
                    (Chain::MAINNET, name)
                };
                let (h, tip) = name
                    .split_once('@')
                    .ok_or("expected demo, pair, nested, spend, mainnet or HEIGHT@HASH")?;
                let height = h.parse().map_err(|_| "invalid height")?;
                if height == 0 {
                    return Err("empty range");
                }
                let hash = hex::decode(tip)
                    .map_err(|_| "invalid tip")?
                    .try_into()
                    .map_err(|_| "wrong tip length")?;
                Ok(Self::Custom(chain, height, hash))
            }
        }
    }
}

// RISC Zero support was dropped due to poor proving performance; prior code is
// preserved on branch `archive/risc0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    OpenVm { exe: Hash, vm: Hash },
    Sp1([u32; 8]),
}

#[derive(Serialize, Deserialize)]
pub enum Job {
    Blocks(Box<Witness>),
    Join(Vec<Receipt>),
}

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub program: Program,
    pub job: Job,
}

pub fn encode<T: Serialize>(value: &T) -> Vec<u8> {
    postcard::to_allocvec(value).expect("protocol encoding")
}
pub fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T> {
    let (value, rest) = postcard::take_from_bytes(data).map_err(|_| "invalid wire encoding")?;
    if !rest.is_empty() {
        return Err("trailing bytes");
    }
    Ok(value)
}

impl Receipt {
    pub fn statement(&self) -> Hash {
        hash(&encode(&("dogecoin/utreexo/v1", self)))
    }
    pub fn seal(&self, program: Program) -> Hash {
        hash(&encode(&(
            "dogecoin/recursive-utreexo/v1",
            program,
            self.statement(),
        )))
    }
    pub fn check_range(&self) -> Result<()> {
        self.before.check(self.chain.genesis)?;
        self.after.check(self.chain.genesis)?;
        self.check_interval()
    }

    // Both endpoints must already have passed State::check.
    pub(super) fn check_interval(&self) -> Result<()> {
        if self.before.height >= self.after.height || self.after.num_leaves < self.before.num_leaves
        {
            return Err("invalid range");
        }
        let activation = self.chain.bip34_height;
        if activation >= NO_BIP30_MATCH
            || self.bip30_safe_until <= activation
            || self.bip30_safe_until <= self.after.height
            || self.bip30_safe_until > NO_BIP30_MATCH
            || (self.before.height.saturating_add(1) >= activation
                && self.bip30_safe_until != NO_BIP30_MATCH)
        {
            return Err("invalid BIP30 bound");
        }
        Ok(())
    }
    pub fn join(children: &[Self]) -> Result<Self> {
        if children.len() < 2 {
            return Err("join requires at least two children");
        }
        let first = &children[0];
        first.check_range()?;
        let mut after = &first.after;
        let mut bip30_safe_until = first.bip30_safe_until;
        for child in &children[1..] {
            if child.chain != first.chain {
                return Err("different chains");
            }
            if after != &child.before {
                return Err("disconnected endpoints");
            }
            child.after.check(first.chain.genesis)?;
            child.check_interval()?;
            after = &child.after;
            bip30_safe_until = bip30_safe_until.min(child.bip30_safe_until);
        }
        let parent = Self {
            chain: first.chain,
            before: first.before.clone(),
            after: after.clone(),
            bip30_safe_until,
        };
        parent.check_interval()?;
        Ok(parent)
    }
    #[cfg(not(target_os = "zkvm"))]
    pub fn require_anchor(&self, profile: Profile) -> Result<()> {
        self.check_range()?;
        if self.chain != profile.chain()
            || self.before != State::genesis(self.chain.genesis)
            || (self.after.height, self.after.tip) != profile.target()
        {
            return Err("wrong genesis or selected tip");
        }
        Ok(())
    }
}

impl Request {
    pub fn evaluate(self, mut verify: impl FnMut(Program, Hash) -> Result<()>) -> Result<Hash> {
        let receipt = match self.job {
            Job::Blocks(w) => execute(*w)?,
            Job::Join(children) => {
                let parent = Receipt::join(&children)?;
                for child in &children {
                    verify(self.program, child.seal(self.program))?;
                }
                parent
            }
        };
        Ok(receipt.seal(self.program))
    }
}
