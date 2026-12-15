use bincode::Options;
use doge_utreexo::{Hash, protocol::Program};
use doge_utreexo_driver::{Engine, Result, run};
use risc0_zkvm::{ExecutorEnv, ProverOpts, Receipt, default_prover};
include!(concat!(env!("OUT_DIR"), "/methods.rs"));

struct RiscZero;
fn decode(data: &[u8]) -> Result<Receipt> {
    Ok(bincode::options()
        .with_fixint_encoding()
        .with_limit(data.len() as u64)
        .reject_trailing_bytes()
        .deserialize(data)?)
}
impl Engine for RiscZero {
    fn program(&self) -> Program {
        Program::RiscZero(DOGE_RISC0_GUEST_ID)
    }
    fn prove(&mut self, input: Vec<u8>, children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
        let mut env = ExecutorEnv::builder();
        env.write(&u32::try_from(input.len())?)?.write_slice(&input);
        for child in children {
            env.add_assumption(decode(&child)?);
        }
        let info = default_prover().prove_with_opts(
            env.build()?,
            DOGE_RISC0_GUEST_ELF,
            &ProverOpts::succinct(),
        )?;
        println!(
            "risc0 user_cycles={} total_cycles={}",
            info.stats.user_cycles, info.stats.total_cycles
        );
        Ok(bincode::serialize(&info.receipt)?)
    }
    fn verify(&self, proof: &[u8], seal: Hash) -> Result<()> {
        let receipt = decode(proof)?;
        receipt.inner.succinct()?;
        receipt.verify(DOGE_RISC0_GUEST_ID)?;
        if receipt.journal.bytes != seal {
            return Err("wrong journal".into());
        }
        Ok(())
    }
}
fn main() -> Result<()> {
    run(|_| Ok(RiscZero))
}
