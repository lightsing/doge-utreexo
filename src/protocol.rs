//! A proof attests a contiguous interval. Batch boundaries and the eventual
//! final checkpoint do not affect the digest of a reusable intermediate proof.
use crate::{ANCHOR, DEMO, GENESIS, HEIGHT, Hash, Receipt, Result, State, Witness, execute, hash};
use hex_literal::hex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Demo,
    Pair,
    Nested,
    Spend,
    Mainnet,
    Custom(u32, Hash),
}

impl Profile {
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
            Self::Custom(h, id) => (h, id),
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
                Ok(Self::Custom(height, hash))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    OpenVm { exe: Hash, vm: Hash },
    Sp1([u32; 8]),
    RiscZero([u32; 8]),
}

#[derive(Serialize, Deserialize)]
pub enum Job {
    Blocks(Box<Witness>),
    Join(Box<[Receipt; 2]>),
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
        hash(&encode(&("dogecoin/mainnet/utreexo/v1", GENESIS, self)))
    }
    pub fn seal(&self, program: Program) -> Hash {
        hash(&encode(&(
            "dogecoin/recursive-utreexo/v1",
            program,
            self.statement(),
        )))
    }
    pub fn check_range(&self) -> Result<()> {
        self.before.check()?;
        self.after.check()?;
        if self.before.height >= self.after.height || self.after.num_leaves < self.before.num_leaves
        {
            return Err("invalid range");
        }
        Ok(())
    }
    pub fn join(left: &Self, right: &Self) -> Result<Self> {
        left.check_range()?;
        right.check_range()?;
        if left.after != right.before {
            return Err("disconnected endpoints");
        }
        Ok(Self {
            before: left.before.clone(),
            after: right.after.clone(),
        })
    }
    pub fn require_anchor(&self, profile: Profile) -> Result<()> {
        self.check_range()?;
        if self.before != State::genesis()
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
                let parent = Receipt::join(&children[0], &children[1])?;
                for child in children.iter() {
                    verify(self.program, child.seal(self.program))?;
                }
                parent
            }
        };
        Ok(receipt.seal(self.program))
    }
}
