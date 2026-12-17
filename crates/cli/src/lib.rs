use doge_utreexo_core::block_limits;
use planchet_consensus::{BlockRef, DecodeError};

/// Convert a Core wire block to witness bytes, preserving the child header and tx count.
pub fn strip_auxpow(mut raw: Vec<u8>) -> Result<Vec<u8>, DecodeError> {
    let block = BlockRef::decode_exact(&raw, block_limits())?;
    let header_len = block.header().bytes().len();
    raw.drain(80..header_len);
    Ok(raw)
}
