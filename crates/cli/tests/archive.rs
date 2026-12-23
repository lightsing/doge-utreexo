//! Exercise the actual producer, scheduler, receipt checks and archive I/O.
//! Use native execution in place of a zkVM so CI doesn't need a GPU.
use doge_utreexo_core::{Hash, Receipt, Witness, execute, protocol::*};
use doge_utreexo_driver::{Engine, Result, decode_receipt_json, run_with_args};
use std::{
    cell::Cell,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "doge-tree-{}-{:?}-{}",
            std::process::id(),
            std::thread::current().id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
    fn prepare(&self, name: &str, target: &str, flags: &[&str]) -> Result<()> {
        let output = Command::new(env!("CARGO_BIN_EXE_doge-utreexo"))
            .arg(target)
            .arg(self.0.join(name))
            .args(flags)
            .output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
        }
        Ok(())
    }
    fn run(&self, engine: &Native, args: &[&str]) -> Result<()> {
        let args = args
            .iter()
            .map(|s| match s.strip_prefix('@') {
                Some(name) => self.0.join(name).to_str().unwrap().to_owned(),
                None => s.to_string(),
            })
            .collect::<Vec<_>>();
        run_with_args(&args, |proving| {
            assert_eq!(
                proving,
                matches!(args[0].as_str(), "prove" | "prove-leaf" | "join-archive")
                    || (args[0] == "--archive" && args[2] != "accept-leaf")
            );
            Ok(engine)
        })
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Native {
    attempts: Cell<usize>,
    joins: Cell<usize>,
    limit: Option<usize>,
    fail_at: Option<usize>,
    version: u32,
}
impl Engine for &Native {
    fn program(&self) -> Program {
        Program::Sp1([self.version; 8])
    }
    fn prove(&mut self, data: Vec<u8>, children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
        let request: Request = decode(&data)?;
        match &request.job {
            Job::Blocks(w) => {
                self.attempts.set(self.attempts.get() + 1);
                if self.fail_at == Some(self.attempts.get()) {
                    return Err("interrupted".into());
                }
                if self.limit.is_some_and(|n| w.blocks.len() > n) {
                    return Err(io::Error::from(io::ErrorKind::OutOfMemory).into());
                }
            }
            Job::Join(_) => self.joins.set(self.joins.get() + 1),
        }
        let mut proofs = children.into_iter();
        let seal = request.evaluate(|program, expected| {
            assert_eq!(program, self.program());
            assert_eq!(proofs.next().unwrap(), expected);
            Ok(())
        })?;
        assert!(proofs.next().is_none());
        Ok(seal.to_vec())
    }
    fn can_split(&self, e: &(dyn std::error::Error + 'static)) -> bool {
        e.downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::OutOfMemory)
    }
    fn verify(&self, proof: &[u8], seal: Hash) -> Result<()> {
        if proof != seal {
            return Err("bad test proof".into());
        }
        Ok(())
    }
}

fn receipt(dir: &Path) -> Result<Receipt> {
    decode_receipt_json(&fs::read(dir.join("final.receipt.json"))?)
}

#[test]
fn remote_leaf_is_bound_to_local_batches_and_reused_in_order() -> Result<()> {
    let tmp = Temp::new()?;
    tmp.prepare(
        "in",
        "spend",
        &["--archive-every", "4", "--blocks-per-proof", "2"],
    )?;
    let cmd = ["--archive", "@tree", "prove", "spend", "@in", "@out"];
    let interrupted = Native {
        fail_at: Some(1),
        ..Native::default()
    };
    assert!(tmp.run(&interrupted, &cmd).is_err());
    let inputs = tmp.0.join("in");
    let job = tmp.0.join("job");
    fs::create_dir(&job)?;
    fs::write(job.join("archive-every"), "4")?;
    fs::write(job.join("count"), "2")?;
    // The worker receives only the second leaf, renumbered from zero.
    for i in 0..2 {
        for ext in ["witness", "receipt.json"] {
            let n = i + 2;
            fs::copy(
                inputs.join(format!("{n:08}.{ext}")),
                job.join(format!("{i:08}.{ext}")),
            )?;
        }
    }
    let worker = Native::default();
    tmp.run(&worker, &["prove-leaf", "@job", "@remote"])?;
    assert_eq!((worker.attempts.get(), worker.joins.get()), (2, 1));
    let r = receipt(&tmp.0.join("remote"))?;
    assert_eq!((r.before.height, r.after.height), (4, 8));
    assert!(tmp.run(&worker, &["verify", "spend", "@remote"]).is_err());
    let main = Native::default();
    let accept = [
        "--archive",
        "@tree",
        "accept-leaf",
        "@in",
        "2",
        "2",
        "4",
        "@remote/final.proof",
    ];
    let path = tmp.0.join("tree/0000000004-0000000008");
    let other = Native {
        version: 1,
        ..Native::default()
    };
    assert!(tmp.run(&other, &accept).is_err());
    for (first, count, start) in [
        ("0", "2", "0"),
        ("2", "2", "8"),
        ("1", "2", "2"),
        ("2", "1", "4"),
        ("2", "0", "4"),
        ("4294967295", "2", "4"),
    ] {
        let mut bad = accept;
        bad[4..7].copy_from_slice(&[first, count, start]);
        assert!(tmp.run(&main, &bad).is_err());
    }
    let proof = tmp.0.join("remote/final.proof");
    let bytes = fs::read(&proof)?;
    fs::write(&proof, b"bad")?;
    assert!(tmp.run(&main, &accept).is_err());
    assert!(!path.exists());
    fs::write(&proof, &bytes)?;
    fs::remove_file(tmp.0.join("remote/final.receipt.json"))?;
    tmp.run(&main, &accept)?;
    tmp.run(&main, &accept)?;
    assert_eq!(receipt(&path)?, r);
    fs::write(path.join("final.proof"), b"bad")?;
    assert!(tmp.run(&main, &accept).is_err());
    assert_eq!(fs::read(path.join("final.proof"))?, b"bad");
    fs::write(path.join("final.proof"), bytes)?;
    // The local GPU can catch up without needing either remote witness again.
    for i in 2..4 {
        fs::remove_file(inputs.join(format!("{i:08}.witness")))?;
    }
    tmp.run(&main, &cmd)?;
    assert_eq!(main.attempts.get(), 168 / 2 - 2);
    tmp.run(&main, &["verify-archive", "spend", "@tree"])?;
    fs::write(job.join("count"), "1")?;
    assert!(
        tmp.run(&worker, &["prove-leaf", "@job", "@partial"])
            .is_err()
    );
    assert!(!tmp.0.join("partial").exists());
    Ok(())
}

#[test]
fn byte_budget_includes_vector_length_and_starting_state() -> Result<()> {
    let tmp = Temp::new()?;
    tmp.prepare("base", "spend", &["--blocks-per-proof", "128"])?;
    let exact = fs::metadata(tmp.0.join("base/00000000.witness"))?.len();
    for (name, cap, count) in [("exact", exact, 128), ("short", exact - 1, 127)] {
        tmp.prepare(name, "spend", &["--max-witness-bytes", &cap.to_string()])?;
        let data = fs::read(tmp.0.join(name).join("00000000.witness"))?;
        assert!(data.len() as u64 <= cap);
        assert_eq!(decode::<Witness>(&data)?.blocks.len(), count);
    }
    for (i, flags) in [
        vec!["--max-witness-bytes", "1"],
        vec!["--max-witness-mb", "0"],
        vec!["--archive-every", "0"],
        vec!["--archive-every", "3"],
        vec!["--max-witness-mb", "1", "--max-witness-bytes", "1"],
    ]
    .iter()
    .enumerate()
    {
        let out = format!("bad{i}");
        assert!(tmp.prepare(&out, "spend", flags).is_err());
        assert!(!tmp.0.join(out).join("count").exists());
    }
    Ok(())
}

#[test]
fn irregular_batches_archive_all_levels_and_resume_after_interruption() -> Result<()> {
    let tmp = Temp::new()?;
    tmp.prepare(
        "in",
        "spend",
        &["--archive-every", "16", "--max-witness-bytes", "1700"],
    )?;
    let dir = tmp.0.join("in");
    let count: usize = fs::read_to_string(dir.join("count"))?.parse()?;
    assert!(count > 11);
    for i in 0..count {
        let data = fs::read(dir.join(format!("{i:08}.witness")))?;
        assert!(data.len() <= 1700);
        let r = execute(decode::<Witness>(&data)?)?;
        assert_eq!(r.before.height / 16, (r.after.height - 1) / 16);
        assert_eq!(
            r,
            decode_receipt_json(&fs::read(dir.join(format!("{i:08}.receipt.json")))?)?
        );
    }
    let cmd = ["--archive", "@tree", "prove", "spend", "@in", "@out"];
    let interrupted = Native {
        fail_at: Some(5),
        ..Native::default()
    };
    assert!(
        tmp.run(&interrupted, &cmd)
            .unwrap_err()
            .to_string()
            .contains("interrupted")
    );
    let tree = tmp.0.join("tree");
    assert!(tree.join("0000000000-0000000016").exists());
    assert!(!tmp.0.join("out").exists());
    let engine = Native::default();
    tmp.run(&engine, &cmd)?;
    assert!(engine.attempts.get() < count);
    let root = receipt(&tmp.0.join("out"))?;
    assert_eq!(
        hex::encode(root.statement()),
        "6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3"
    );
    // 10 complete leaves, 5 + 2 + 1 parents, one tail and the index.
    assert_eq!(fs::read_dir(&tree)?.count(), 20);
    for end in (16..=160).step_by(16) {
        let mut size = 16;
        while end % size == 0 {
            let node = tree.join(format!("{:010}-{end:010}", end - size));
            assert_eq!(receipt(&node)?.before.height, end - size);
            size *= 2;
        }
    }
    let target = receipt(&tree.join("0000000096-0000000112"))?.after;
    let checkpoint = format!("112@{}", hex::encode(target.tip));
    let read = Native::default();
    tmp.run(
        &read,
        &[
            "--json",
            "@cover.json",
            "verify-archive",
            &checkpoint,
            "@tree",
        ],
    )?;
    tmp.run(&read, &["verify-archive", "spend", "@tree"])?;
    assert_eq!((read.attempts.get(), read.joins.get()), (0, 0));
    tmp.run(
        &read,
        &["join-archive", &checkpoint, "@tree", "@historical"],
    )?;
    assert_eq!((read.attempts.get(), read.joins.get()), (0, 1));
    tmp.run(
        &read,
        &[
            "--json",
            "@single.json",
            "verify",
            &checkpoint,
            "@historical",
        ],
    )?;
    assert_eq!(
        fs::read(tmp.0.join("cover.json"))?,
        fs::read(tmp.0.join("single.json"))?
    );
    assert!(
        tmp.run(
            &read,
            &["verify", &checkpoint, "@tree/0000000096-0000000112"]
        )
        .is_err()
    );
    assert!(
        tmp.run(&read, &["verify-archive", "demo", "@tree"])
            .is_err()
    );
    assert!(
        tmp.run(
            &read,
            &[
                "verify-archive",
                &format!("112@{}", "00".repeat(32)),
                "@tree"
            ]
        )
        .is_err()
    );
    let foreign = Native {
        version: 1,
        ..Native::default()
    };
    assert!(
        tmp.run(&foreign, &["verify-archive", "spend", "@tree"])
            .is_err()
    );
    tmp.prepare(
        "new",
        "spend",
        &["--archive-every", "16", "--blocks-per-proof", "5"],
    )?;
    tmp.run(
        &read,
        &["--archive", "@tree", "prove", "spend", "@new", "@reused"],
    )?;
    assert_eq!(read.attempts.get(), 0);
    assert_eq!(receipt(&tmp.0.join("reused"))?, root);
    fs::write(tree.join("0000000000-0000000064/final.proof"), b"corrupt")?;
    assert!(
        tmp.run(&read, &["verify-archive", &checkpoint, "@tree"])
            .is_err()
    );
    assert!(
        tmp.run(
            &read,
            &["--archive", "@tree", "prove", "spend", "@in", "@bad"]
        )
        .is_err()
    );
    assert!(!tmp.0.join("bad").exists());
    Ok(())
}

#[test]
fn guest_exit_splits_and_extension_completes_a_partial_leaf() -> Result<()> {
    let tmp = Temp::new()?;
    let engine = Native {
        limit: Some(3),
        ..Native::default()
    };
    tmp.prepare("prefix", "pair", &["--archive-every", "16"])?;
    tmp.run(
        &engine,
        &["--archive", "@tree", "prove", "pair", "@prefix", "@two"],
    )?;
    tmp.prepare(
        "suffix",
        "spend",
        &[
            "--after",
            "2",
            "--archive-every",
            "16",
            "--max-witness-mb",
            "1",
        ],
    )?;
    tmp.run(
        &engine,
        &[
            "--archive",
            "@tree",
            "extend",
            "spend",
            "@two",
            "@suffix",
            "@out",
        ],
    )?;
    assert!(engine.attempts.get() > 56);
    tmp.run(&engine, &["verify-archive", "pair", "@tree"])?;
    tmp.run(&engine, &["verify-archive", "spend", "@tree"])?;
    tmp.run(&engine, &["join-archive", "spend", "@tree", "@again"])?;
    assert_eq!(receipt(&tmp.0.join("out"))?, receipt(&tmp.0.join("again"))?);
    let fail = Native {
        limit: Some(0),
        ..Native::default()
    };
    assert!(
        tmp.run(&fail, &["prove", "pair", "@prefix", "@bad"])
            .is_err()
    );
    assert_eq!(fail.attempts.get(), 2);
    assert!(!tmp.0.join("bad").exists());
    Ok(())
}

#[test]
fn reject_wrong_width_crossed_boundaries_and_invalid_retry_input() -> Result<()> {
    let tmp = Temp::new()?;
    let engine = Native::default();
    tmp.prepare("in", "nested", &["--archive-every", "4"])?;
    let cmd = ["--archive", "@tree", "prove", "nested", "@in", "@out"];
    let marker = tmp.0.join("in/archive-every");
    fs::write(&marker, "2")?;
    assert!(
        tmp.run(&engine, &cmd)
            .unwrap_err()
            .to_string()
            .contains("crosses height")
    );
    fs::write(&marker, "4")?;
    assert!(
        tmp.run(&engine, &cmd)
            .unwrap_err()
            .to_string()
            .contains("interval mismatch")
    );
    assert_eq!(engine.attempts.get(), 0);
    let file = tmp.0.join("in/00000000.witness");
    let mut w: Witness = decode(&fs::read(&file)?)?;
    w.blocks[3].raw[0] ^= 1;
    fs::write(file, encode(&w))?;
    let fail = Native {
        limit: Some(1),
        ..Native::default()
    };
    assert!(tmp.run(&fail, &["prove", "nested", "@in", "@bad"]).is_err());
    assert_eq!(fail.attempts.get(), 1);
    assert_eq!(fail.joins.get(), 0);
    Ok(())
}

#[cfg(unix)]
#[path = "support/rpc.rs"]
mod rpc;

#[cfg(feature = "history")]
#[path = "support/snapshot.rs"]
mod snapshot;
