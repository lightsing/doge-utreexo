//! A proof attests a contiguous interval. Batch boundaries and the eventual
//! final checkpoint do not affect the digest of a reusable intermediate proof.
use crate::{Hash, Hasher, NO_BIP30_MATCH, Receipt, Result, Witness, execute};
use serde::{Deserialize, Serialize};

// RISC Zero support was dropped due to poor proving performance; prior code is
// preserved on branch `archive/risc0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    OpenVm { exe: Hash, vm: Hash },
    Sp1([u32; 8]),
}

#[derive(Serialize, Deserialize)]
pub enum Job<T = Vec<u8>> {
    Blocks(Box<Witness<T>>),
    Join(Vec<Receipt>),
}

#[derive(Serialize, Deserialize)]
pub struct Request<T = Vec<u8>> {
    pub program: Program,
    pub job: Job<T>,
}

pub fn encode<T: Serialize>(value: &T) -> Vec<u8> {
    postcard::to_allocvec(value).expect("protocol encoding")
}
/// Postcard encodes both byte sequences and byte strings as a varint length
/// followed by raw bytes. With `Request<&[u8]>`, Serde borrows those bytes
/// from `data` through the payload type's `Deserialize<'a>` implementation.
pub fn decode<'a, T: Deserialize<'a>>(data: &'a [u8]) -> Result<T> {
    let (value, rest) = postcard::take_from_bytes(data).map_err(|_| "invalid wire encoding")?;
    if !rest.is_empty() {
        return Err("trailing bytes");
    }
    Ok(value)
}

// Feed the same wire encoding directly into SHA-256, including variable-length roots.
impl postcard::ser_flavors::Flavor for Hasher {
    type Output = Hash;

    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.update(&[byte]);
        Ok(())
    }

    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        self.update(bytes);
        Ok(())
    }

    fn finalize(self) -> postcard::Result<Hash> {
        Ok(self.finalize())
    }
}

fn hash_encoded(value: &impl Serialize) -> Hash {
    postcard::serialize_with_flavor(value, Hasher::new()).expect("protocol encoding")
}

impl Receipt {
    pub fn statement(&self) -> Hash {
        hash_encoded(&("dogecoin/utreexo/v1", self))
    }
    pub fn seal(&self, program: Program) -> Hash {
        hash_encoded(&("dogecoin/recursive-utreexo/v1", program, self.statement()))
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
}

impl<T: AsRef<[u8]>> Request<T> {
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
