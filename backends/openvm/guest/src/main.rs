use doge_utreexo_core::protocol::{Program, Request, decode};
use openvm::io::{read_vec, reveal_bytes32};
use openvm_verify_stark_guest::{ProofOutput, verify_stark};

fn main() {
    let input = read_vec();
    let request: Request<&[u8]> = decode(&input).unwrap();
    let output = request
        .evaluate(|program, seal| {
            let Program::OpenVm { exe, vm } = program else {
                return Err("wrong VM");
            };
            let input_commit = read_vec().try_into().map_err(|_| "invalid proof handle")?;
            verify_stark::<0>(
                &input_commit,
                &ProofOutput {
                    app_exe_commit: exe,
                    app_vm_commit: vm,
                    user_public_values: seal.to_vec(),
                },
            );
            Ok(())
        })
        .unwrap();
    reveal_bytes32(output);
}
