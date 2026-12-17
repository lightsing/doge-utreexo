use bincode::Options;
use doge_utreexo_core::{Hash, protocol::Program};
use doge_utreexo_driver::{Engine, Result, run};
use sp1_sdk::{
    SP1Proof, SP1ProvingKey,
    blocking::{CpuProver, LightProver, ProverClient, prelude::*},
};

enum Client {
    Prover(CpuProver),
    Verifier(LightProver),
}

struct Sp1 {
    client: Client,
    pk: SP1ProvingKey,
}

fn decode(bytes: &[u8]) -> Result<SP1ProofWithPublicValues> {
    Ok(bincode::options()
        .with_fixint_encoding()
        .with_limit(bytes.len() as u64)
        .reject_trailing_bytes()
        .deserialize(bytes)?)
}
impl Engine for Sp1 {
    fn program(&self) -> Program {
        Program::Sp1(self.pk.verifying_key().hash_u32())
    }
    fn prove(&mut self, input: Vec<u8>, children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
        let mut stdin = SP1Stdin::from(&input);
        for child in children {
            let SP1Proof::Compressed(proof) = decode(&child)?.proof else {
                return Err("expected a compressed subproof".into());
            };
            stdin.write_proof(*proof, self.pk.verifying_key().vk.clone());
        }
        let Client::Prover(client) = &self.client else {
            return Err("verifier cannot prove".into());
        };
        let proof = client.prove(&self.pk, stdin).compressed().run()?;
        Ok(bincode::serialize(&proof)?)
    }
    fn verify(&self, bytes: &[u8], seal: Hash) -> Result<()> {
        let proof = decode(bytes)?;
        if !matches!(proof.proof, SP1Proof::Compressed(_)) {
            return Err("expected a compressed proof".into());
        }
        match &self.client {
            Client::Prover(c) => c.verify(&proof, self.pk.verifying_key(), None)?,
            Client::Verifier(c) => c.verify(&proof, self.pk.verifying_key(), None)?,
        }
        if proof.public_values.as_slice() != seal {
            return Err("wrong SP1 public values".into());
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    run(|proving| {
        let elf = include_elf!("doge-sp1-guest");
        let (client, pk) = if proving {
            let client = ProverClient::builder().cpu().build();
            let pk = client.setup(elf)?;
            (Client::Prover(client), pk)
        } else {
            let client = ProverClient::builder().light().build();
            let pk = client.setup(elf)?;
            (Client::Verifier(client), pk)
        };
        Ok(Sp1 { client, pk })
    })
}
