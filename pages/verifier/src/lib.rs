//! One browser worker instantiates this module for a single genesis prefix.
//! Proofs and JSON are untrusted. The key and block hashes are build inputs.
use doge_utreexo_core::{Receipt, State, hash, protocol::Program};
use doge_utreexo_driver::{GENESIS, HEIGHT, MAINNET, decode_receipt_json};
use hex_literal::hex;
use openvm_verify_stark_host::{
    VmStarkProof, verify_vm_stark_proof_decoded, vk::VmStarkVerifyingKey,
};
use p3_field::PrimeField32;
use std::cell::RefCell;

const KEY: &[u8] = include_bytes!("../guest-v1.vk");
const PIN: [u8; 32] = hex!("1f50e707484af3ea7a517b8627de4f15f0202ec4571b03f9494e09dad952dd46");
const TIPS: &[u8; 1012 * 32] = include_bytes!("../checkpoints.bin");
const CAP: usize = 512 * 1024;
thread_local! {
    static INPUT: RefCell<Vec<u8>> = RefCell::new(vec![0; CAP]);
    static LAST: RefCell<Option<State>> = const { RefCell::new(None) };
}

// JS writes a receipt followed by its proof into this fixed-size buffer.
#[unsafe(no_mangle)]
pub extern "C" fn input() -> *mut u8 {
    INPUT.with_borrow_mut(|buf| buf.as_mut_ptr())
}

fn verify(
    data: &[u8],
    len: usize,
    start: u32,
    end: u32,
) -> Result<Receipt, Box<dyn std::error::Error>> {
    if start >= end || end > HEIGHT || (end != HEIGHT && end % 1024 != 0) || hash(KEY) != PIN {
        return Err("invalid checkpoint or key".into());
    }
    let (format, program, vk): (String, Program, VmStarkVerifyingKey) = bitcode::deserialize(KEY)?;
    if format != "dogecoin/bootstrap/openvm-2.1/v1" || !matches!(program, Program::OpenVm { .. }) {
        return Err("invalid program".into());
    }
    let (json, bytes) = data.split_at(len);
    let r = decode_receipt_json(json)?;
    r.check_range()?;
    let offset = end.div_ceil(1024) as usize * 32;
    if r.chain != MAINNET
        || r.before.height != start
        || r.after.height != end
        || r.after.tip != TIPS[offset..offset + 32]
        || !LAST.with_borrow(|prev| match prev {
            None => r.before == State::genesis(GENESIS),
            Some(state) => state == &r.before,
        })
    {
        return Err("wrong interval, chain or checkpoint".into());
    }
    let proof = VmStarkProof::decode_from_bytes_using_vk(&vk.mvk, &vk.baseline, bytes)?;
    verify_vm_stark_proof_decoded(&vk, &proof)?;
    if !proof
        .user_pvs_proof
        .public_values
        .iter()
        .map(|x| x.as_canonical_u32())
        .eq(r.seal(program).map(u32::from))
    {
        return Err("public values differ".into());
    }
    Ok(r)
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_next(start: u32, end: u32, json_len: usize, total: usize) -> bool {
    if json_len > 65536 || total > CAP || json_len >= total {
        return false;
    }
    INPUT.with_borrow(|buf| match verify(&buf[..total], json_len, start, end) {
        Ok(r) => {
            LAST.with_borrow_mut(|last| *last = Some(r.after));
            true
        }
        Err(_) => false,
    })
}
