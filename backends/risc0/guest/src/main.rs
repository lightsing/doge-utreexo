#![no_main]
use doge_utreexo::protocol::{Program, Request, decode};
use risc0_zkvm::guest::env;
risc0_zkvm::guest::entry!(main);
fn main() {
    let size: u32 = env::read();
    let mut input = vec![0; size as usize];
    env::read_slice(&mut input);
    let request: Request = decode(&input).unwrap();
    let output = request
        .evaluate(|program, seal| {
            let Program::RiscZero(image) = program else {
                return Err("wrong VM");
            };
            env::verify(image, &seal).unwrap();
            Ok(())
        })
        .unwrap();
    env::commit_slice(&output);
}
