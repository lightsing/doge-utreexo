#![no_main]
use doge_utreexo_core::{
    hash,
    protocol::{Program, Request, decode},
};
use sp1_zkvm::{io, lib::verify::verify_sp1_proof};
sp1_zkvm::entrypoint!(main);
pub fn main() {
    let input = io::read_vec();
    let request: Request<&[u8]> = decode(&input).unwrap();
    let output = request
        .evaluate(|program, seal| {
            let Program::Sp1(key) = program else {
                return Err("wrong VM");
            };
            verify_sp1_proof(&key, &hash(&seal));
            Ok(())
        })
        .unwrap();
    io::commit_slice(&output);
}
