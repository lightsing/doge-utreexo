use doge_utreexo_core::{Hash, hash, protocol::Program};
use doge_utreexo_driver::{Engine, Result, run_with_args};
use openvm_sdk::{
    DeferralInput, F, Sdk, StdIn, VmStarkProof,
    config::{AggregationSystemParams, AppConfig, default_system_params},
    openvm_circuit::arch::{ExecutionError, instructions::exe::VmExe},
    prover::DeferralAggProver,
};
use openvm_sdk_config::{SdkVmConfig, deferral::SupportedDeferral};
use openvm_stark_backend::{codec::Encode, p3_field::PrimeField32};
use openvm_stark_sdk::config::{baby_bear_poseidon2::Digest, hook_params_with_100_bits_security};
use openvm_transpiler::{elf::Elf, openvm_platform::memory::MEM_SIZE};
use openvm_verify_stark_circuit::extension::{get_deferral_state, get_raw_deferral_results};
use openvm_verify_stark_host::{verify_vm_stark_proof_decoded, vk::VmStarkVerifyingKey};
use std::{
    env,
    fs::File,
    io::{Read, Write},
    path::Path,
    sync::Arc,
};

const KEY_FORMAT: &str = "dogecoin/bootstrap/openvm-2.1/v1";
const KEY_LIMIT: u64 = 64 * 1024 * 1024;

struct ProvingContext {
    sdk: Sdk,
    exe: Arc<VmExe<F>>,
    cached: Digest,
}

struct OpenVm {
    prover: Option<ProvingContext>,
    vk: VmStarkVerifyingKey,
    program: Program,
}

// The deferred verifier serializes field elements as canonical little-endian words.
fn digest_bytes(d: Digest) -> Hash {
    d.map(|f| f.as_canonical_u32().to_le_bytes())
        .as_flattened()
        .try_into()
        .unwrap()
}

impl OpenVm {
    fn setup() -> Result<Self> {
        let app = default_system_params();
        let agg = AggregationSystemParams::default();
        let system = SdkVmConfig::riscv32().system.config;
        let deferral = DeferralAggProver::verify_stark(
            &agg,
            hook_params_with_100_bits_security(),
            system.memory_config.memory_dimensions(),
            system.num_public_values,
        );
        let config = deferral
            .multi_deferral_circuit_prover
            .make_config(vec![SupportedDeferral::VerifyStark]);
        let vm = SdkVmConfig::builder()
            .system(Default::default())
            .rv32i(Default::default())
            .rv32m(Default::default())
            .io(Default::default())
            .sha2(Default::default())
            .deferral(config)
            .build()
            .optimize();
        let sdk = Sdk::builder()
            .app_config(AppConfig::new(vm, app))
            .agg_params(agg)
            .deferral_agg_prover(deferral)
            .build()?;
        let elf = if let Some(path) = env::var_os("DOGE_OPENVM_ELF") {
            Elf::decode(&std::fs::read(path)?, MEM_SIZE as u32)
                .map_err(|error| error.to_string())?
        } else {
            let guest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../guest");
            let flags = std::fs::read_to_string(guest.join("rustflags.txt"))?;
            let options = openvm_build::GuestOptions::default().with_rustc_flags(flags.lines());
            sdk.build(options, guest, &None, None)?
        };
        let exe = sdk.convert_to_exe(elf)?;
        let prover = sdk.prover(exe.clone())?;
        let baseline = prover.generate_baseline();
        let program = Program::OpenVm {
            exe: digest_bytes(baseline.app_exe_commit()),
            vm: digest_bytes(prover.app_vm_commit()),
        };
        let vk = VmStarkVerifyingKey {
            mvk: sdk.agg_vk().as_ref().clone(),
            baseline,
        };
        let [cached] = sdk
            .deferral_circuit_cached_commits(0)?
            .try_into()
            .map_err(|_| "expected one verifier circuit")?;
        Ok(Self {
            prover: Some(ProvingContext {
                sdk,
                exe,
                cached: cached.into(),
            }),
            vk,
            program,
        })
    }

    // Exported by a trusted build. Never import a key from a proof package.
    fn export(&self, path: &str) -> Result<()> {
        let bytes = bitcode::serialize(&(KEY_FORMAT, self.program, &self.vk))?;
        if bytes.len() as u64 > KEY_LIMIT {
            return Err("oversize verification key".into());
        }
        File::create_new(path)?.write_all(&bytes)?;
        println!("trusted_vk_sha256={}", hex::encode(hash(&bytes)));
        Ok(())
    }

    fn pinned(path: &str, pin: &str) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(KEY_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        // Authenticate before decoding. The caller pins this separately from the prover.
        if bytes.len() as u64 > KEY_LIMIT || hex::encode(hash(&bytes)) != pin {
            return Err("verification key pin mismatch".into());
        }
        let (format, program, vk): (String, Program, VmStarkVerifyingKey) =
            bitcode::deserialize(&bytes)?;
        if format != KEY_FORMAT
            || !matches!(program, Program::OpenVm{exe,..} if exe==digest_bytes(vk.baseline.app_exe_commit()))
        {
            return Err("unexpected verification key or program".into());
        }
        Ok(Self {
            prover: None,
            vk,
            program,
        })
    }

    fn decode(&self, data: &[u8]) -> std::io::Result<VmStarkProof> {
        VmStarkProof::decode_from_bytes_using_vk(&self.vk.mvk, &self.vk.baseline, data)
    }
}

fn guest_exit_one(error: &(dyn std::error::Error + 'static)) -> bool {
    // OpenVM 2.1's bump allocator terminates with code 1. This code
    // isn't unique to OOM, so the driver replays before bisecting.
    let mut cause = Some(error);
    while let Some(err) = cause {
        if matches!(
            err.downcast_ref::<ExecutionError>(),
            Some(ExecutionError::FailedWithExitCode(1))
        ) {
            return true;
        }
        cause = err.source();
    }
    false
}
impl Engine for OpenVm {
    fn can_split(&self, error: &(dyn std::error::Error + 'static)) -> bool {
        guest_exit_one(error)
    }
    fn program(&self) -> Program {
        self.program
    }
    fn prove(&mut self, input: Vec<u8>, children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
        let ctx = self.prover.as_ref().ok_or("missing proving context")?;
        let mut stdin = StdIn::from_bytes(&input);
        let mut deferrals = Vec::new();
        if !children.is_empty() {
            let proofs = children
                .iter()
                .map(|b| self.decode(b))
                .collect::<std::io::Result<Vec<_>>>()?;
            for raw in get_raw_deferral_results(&self.vk, &proofs, ctx.cached)? {
                stdin.write_bytes(&raw.input);
            }
            stdin.deferrals = vec![get_deferral_state(&self.vk, &proofs, ctx.cached, 0)?];
            deferrals.push(DeferralInput::from_inputs(&proofs));
        }
        let (proof, _) = ctx.sdk.prove(ctx.exe.clone(), stdin, &deferrals)?;
        let mut bytes = Vec::new();
        proof.encode(&mut bytes)?;
        Ok(bytes)
    }
    fn verify(&self, bytes: &[u8], seal: Hash) -> Result<()> {
        let proof = self.decode(bytes)?;
        verify_vm_stark_proof_decoded(&self.vk, &proof)?;
        if !proof
            .user_pvs_proof
            .public_values
            .iter()
            .map(|x| x.as_canonical_u32())
            .eq(seal.map(u32::from))
        {
            return Err("wrong OpenVM public values".into());
        }
        Ok(())
    }
}
fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [cmd, path] if cmd == "export-vk" => OpenVm::setup()?.export(path),
        [flag, path, pin, rest @ ..] if flag == "--trusted-vk" => run_with_args(rest, |proving| {
            if proving {
                return Err("a pinned key can only verify".into());
            }
            OpenVm::pinned(path, pin)
        }),
        _ => run_with_args(&args, |_| OpenVm::setup()),
    }
}

#[test]
fn only_retry_guest_exit_one_through_sdk_wrappers() {
    use openvm_sdk::{SdkError, openvm_circuit::arch::VirtualMachineError};
    for code in [1, 2] {
        let failure = || VirtualMachineError::Execution(ExecutionError::FailedWithExitCode(code));
        assert_eq!(
            guest_exit_one(&SdkError::Other(failure().into())),
            code == 1
        );
        assert_eq!(guest_exit_one(&SdkError::Vm(failure())), code == 1);
    }
    assert!(!guest_exit_one(&std::io::Error::other(
        "program exit code 1"
    )));
}
