//! Keep rustreexo's sentinel and encoding semantics, changing only compression.
use super::Leaf;
use rustreexo::{node_hash::AccumulatorHash, prelude::io};
use std::fmt;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct Node(pub Leaf);

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl AccumulatorHash for Node {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn empty() -> Self {
        Self(Leaf::empty())
    }
    fn is_placeholder(&self) -> bool {
        self.0.is_placeholder()
    }
    fn placeholder() -> Self {
        Self(Leaf::placeholder())
    }
    fn write<W: io::Write>(&self, writer: &mut W) -> io::Result<()> {
        self.0.write(writer)
    }
    fn read<R: io::Read>(reader: &mut R) -> io::Result<Self> {
        Leaf::read(reader).map(Self)
    }

    fn parent_hash(left: &Self, right: &Self) -> Self {
        #[cfg(all(target_os = "zkvm", feature = "openvm"))]
        {
            Self(Leaf::Some(sha512_256::parent(&left.0, &right.0)))
        }
        #[cfg(not(all(target_os = "zkvm", feature = "openvm")))]
        {
            Self(Leaf::parent_hash(&left.0, &right.0))
        }
    }
}

#[cfg(all(target_os = "zkvm", feature = "openvm"))]
mod sha512_256 {
    use crate::Hash;

    // FIPS 180-4 §5.3.6.2. SHA-512/256 has its own initial state.
    const IV: [u64; 8] = [
        0x22312194fc2bf72c,
        0x9f555fa3c84c64c2,
        0x2393b86b6f53b151,
        0x963877195940eabd,
        0x96283ee2a88effe3,
        0xbe5e1e2553863992,
        0x2b0199fc2c85b8aa,
        0x0eb72ddc81c52ca2,
    ];

    #[repr(align(4))]
    struct Block([u8; 128]);

    pub(super) fn parent(left: &Hash, right: &Hash) -> Hash {
        let mut block = Block([0; 128]);
        block.0[..32].copy_from_slice(left);
        block.0[32..64].copy_from_slice(right);
        block.0[64] = 0x80;
        block.0[112..].copy_from_slice(&512u128.to_be_bytes());

        let mut state = [0u64; 8];
        // SAFETY: distinct aligned 64/128/64-byte buffers. RV32 stores the
        // chaining words in the little-endian layout required by OpenVM.
        unsafe {
            openvm_sha2_guest::zkvm_sha512_impl(
                IV.as_ptr().cast(),
                block.0.as_ptr(),
                state.as_mut_ptr().cast(),
            );
        }
        let mut digest = [0; 32];
        for (chunk, word) in digest.as_chunks_mut::<8>().0.iter_mut().zip(state) {
            *chunk = word.to_be_bytes();
        }
        digest
    }
}
