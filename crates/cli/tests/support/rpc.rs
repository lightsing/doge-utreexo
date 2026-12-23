//! Offline end-to-end tests. The CLI invokes this test binary as its prover,
//! running the real streaming driver with the native test engine.
use super::*;
use doge_utreexo_core::{display, double};
use serde_json::{Value, json};
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    thread,
    time::{Duration, Instant},
};

#[test]
fn prover() -> Result<()> {
    let Ok(s) = env::var("TEST_PROVER_ARGS") else {
        return Ok(());
    };
    for key in ["DOGE_RPC_URL", "DOGE_RPC_USER", "DOGE_RPC_PASSWORD"] {
        assert!(env::var_os(key).is_none());
    }
    let args = s.lines().map(str::to_owned).collect::<Vec<_>>();
    let engine = Native::default();
    run_with_args(&args, |_| Ok(&engine))
}

fn serve(tmp: &Temp, mode: &'static str) -> Result<Command> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/", listener.local_addr()?);
    let root = tmp.0.clone();
    thread::spawn(move || {
        let mut data = include_bytes!("../../../../fixtures/mainnet-0-168.bin").as_slice();
        let mut blocks = Vec::new();
        while !data.is_empty() {
            let len = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
            let raw = &data[8..8 + len];
            blocks.push((hex::encode(display(double(&raw[..80]))), hex::encode(raw)));
            data = &data[8 + len..];
        }
        listener.set_nonblocking(true).unwrap();
        let mut retried = false;
        while root.exists() {
            let Ok((mut sock, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            sock.set_nonblocking(false).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&mut sock);
            let mut length = 0;
            let mut auth = false;
            for line in reader.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(": ") {
                    if k.eq_ignore_ascii_case("content-length") {
                        length = v.parse().unwrap();
                    }
                    if k.eq_ignore_ascii_case("authorization") {
                        auth = v == "Basic dGVzdDp0ZXN0";
                    }
                }
            }
            let mut buf = vec![0; length];
            reader.read_exact(&mut buf).unwrap();
            let query: Vec<Value> = serde_json::from_slice(&buf).unwrap();
            let mut result = Vec::new();
            let mut status = if auth { 200 } else { 401 };
            if mode == "retry" && !retried {
                status = 503;
                retried = true;
            }
            for req in query.iter().rev() {
                let h = req["id"].as_u64().unwrap() as usize;
                let (hash, raw) = &blocks[h];
                let value = if req["method"] == "getblockhash" {
                    assert_eq!(req["params"], json!([h]));
                    if (mode == "anchor" && h == 4) || (mode == "stale" && h == 2) {
                        &blocks[0].0
                    } else {
                        hash
                    }
                } else {
                    assert_eq!(req["params"], json!([hash, 0]));
                    if mode == "resume" && h <= 2 {
                        status = 400;
                    }
                    if h == 4 && mode == "gate" {
                        // Do not release the last block until the first pair
                        // has actually been proved, before count exists.
                        let limit = Instant::now() + Duration::from_secs(5);
                        while !root.join("tree/0000000000-0000000002/final.proof").exists() {
                            if Instant::now() > limit {
                                status = 400;
                                break;
                            }
                            thread::sleep(Duration::from_millis(10));
                        }
                        assert!(!root.join("input/count").exists());
                    }
                    if mode == "corrupt" && h == 3 {
                        &blocks[1].1
                    } else {
                        raw
                    }
                };
                result.push(
                    json!({"result":value, "id":if mode=="duplicate" {0} else {h},"error":null}),
                );
            }
            let body = serde_json::to_string(&result).unwrap();
            let _ = write!(
                sock,
                "HTTP/1.1 {status} Response\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let script = tmp.0.join("prover");
    fs::write(
        &script,
        r#"#!/bin/sh
export TEST_PROVER_ARGS="$(printf '%s\n' "$@")"
exec "$TEST_EXE" --exact rpc::prover --nocapture
"#,
    )?;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_doge-utreexo"));
    cmd.current_dir(&tmp.0)
        .env("TEST_EXE", env::current_exe()?)
        .env("DOGE_RPC_URL", url)
        .env("DOGE_RPC_USER", "test")
        .env("DOGE_RPC_PASSWORD", "test")
        .env("NO_PROXY", "127.0.0.1")
        .arg("prepare-rpc");
    Ok(cmd)
}

#[test]
fn first_leaf_is_proved_while_rpc_is_still_fetching() -> Result<()> {
    let tmp = Temp::new()?;
    let out = serve(&tmp, "gate")?
        .args([
            "nested",
            "input",
            "--rpc-batch",
            "2",
            "--rpc-workers",
            "1",
            "--archive-every",
            "2",
            "--blocks-per-proof",
            "1",
            "--prove",
            "./prover",
            "--archive",
            "tree",
            "--output",
            "out",
        ])
        .output()?;
    assert!(out.status.success(), "{out:?}");
    tmp.run(&Native::default(), &["verify", "nested", "@out"])?;
    tmp.run(&Native::default(), &["verify-archive", "pair", "@tree"])?;
    Ok(())
}

#[test]
fn retry_and_reordered_batches_match_file_input() -> Result<()> {
    let tmp = Temp::new()?;
    let flags = [
        "--archive-every",
        "16",
        "--max-witness-bytes",
        "1700",
        "--after",
        "2",
    ];
    tmp.prepare("file", "spend", &flags)?;
    let out = serve(&tmp, "retry")?
        .args(["spend", "input", "--rpc-workers", "3", "--rpc-batch", "13"])
        .args(flags)
        .output()?;
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("retry=1"));
    for f in fs::read_dir(tmp.0.join("file"))? {
        let f = f?;
        assert_eq!(
            fs::read(f.path())?,
            fs::read(tmp.0.join("input").join(f.file_name()))?
        );
    }
    Ok(())
}

#[test]
fn errors_do_not_publish_completed_input_or_final_proof() -> Result<()> {
    for (mode, expected) in [
        ("duplicate", "duplicate RPC id"),
        ("anchor", "selected genesis"),
        ("corrupt", "block hash mismatch"),
        ("auth", "HTTP 401"),
        ("prover", "prover"),
    ] {
        let tmp = Temp::new()?;
        let mut cmd = serve(&tmp, mode)?;
        if mode == "auth" {
            cmd.env("DOGE_RPC_PASSWORD", "wrong-password");
        }
        let out = cmd
            .args([
                "nested",
                "input",
                "--archive-every",
                "2",
                "--prove",
                if mode == "prover" {
                    "false"
                } else {
                    "./prover"
                },
                "--archive",
                "tree",
                "--output",
                "out",
            ])
            .output()?;
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(expected), "{out:?}");
        assert!(!err.contains("wrong-password"));
        assert!(!tmp.0.join("out").exists());
        if mode != "prover" {
            assert!(!tmp.0.join("input/count").exists());
        }
    }
    Ok(())
}

#[test]
fn extend_stream_completes_a_partial_archived_leaf() -> Result<()> {
    let tmp = Temp::new()?;
    let engine = Native::default();
    tmp.prepare("first", "pair", &["--archive-every", "4"])?;
    tmp.run(
        &engine,
        &["--archive", "@tree", "prove", "pair", "@first", "@prefix"],
    )?;
    let out = serve(&tmp, "ok")?
        .args([
            "nested",
            "suffix",
            "--archive-every",
            "4",
            "--after",
            "2",
            "--prefix",
            "prefix",
            "--prove",
            "./prover",
            "--archive",
            "tree",
            "--output",
            "out",
        ])
        .output()?;
    assert!(out.status.success(), "{out:?}");
    tmp.run(&engine, &["verify", "nested", "@out"])?;
    tmp.run(&engine, &["verify-archive", "pair", "@tree"])?;
    tmp.run(&engine, &["verify-archive", "nested", "@tree"])?;
    Ok(())
}

#[test]
fn truncated_stream_keeps_only_completed_leaves() -> Result<()> {
    use std::process::Stdio;
    let tmp = Temp::new()?;
    tmp.prepare("in", "nested", &["--archive-every", "2"])?;
    let mut child = Command::new(env::current_exe()?)
        .args(["--exact", "rpc::prover", "--nocapture"])
        .current_dir(&tmp.0)
        .env_remove("DOGE_RPC_USER")
        .env_remove("DOGE_RPC_PASSWORD")
        .env_remove("DOGE_RPC_URL")
        .env(
            "TEST_PROVER_ARGS",
            "--archive\ntree\nprove-stream\nnested\nin\nout",
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(&1u32.to_le_bytes())?;
    let output = child.wait_with_output()?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("producer stopped before target"),
        "{output:?}"
    );
    assert!(!tmp.0.join("out").exists());
    let engine = Native::default();
    tmp.run(&engine, &["verify-archive", "pair", "@tree"])?;
    tmp.run(
        &engine,
        &["--archive", "@tree", "prove", "nested", "@in", "@out"],
    )?;
    assert_eq!(engine.attempts.get(), 1);
    Ok(())
}

#[cfg(feature = "history")]
#[test]
fn resume_forest_and_prove_spent_outputs() -> Result<()> {
    use doge_utreexo_core::{changes, coin_leaf};
    let tmp = Temp::new()?;
    let db = tmp.0.join("forest");
    tmp.prepare("prefix", "pair", &["--forest-db", db.to_str().unwrap()])?;
    assert!(
        tmp.prepare("wrong", "spend", &["--forest-db", db.to_str().unwrap()])
            .is_err()
    );
    let flags = [
        "--after",
        "2",
        "--archive-every",
        "16",
        "--blocks-per-proof",
        "1",
    ];
    tmp.prepare("memory", "spend", &flags)?;
    let missing = serve(&tmp, "resume")?
        .args(["spend", "unexpected-replay", "--forest-db", "missing"])
        .args(flags)
        .output()?;
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("existing --forest-db"));
    assert!(!tmp.0.join("missing").exists());
    assert!(!tmp.0.join("unexpected-replay").exists());
    let stale = serve(&tmp, "stale")?
        .args(["spend", "stale", "--forest-db", "forest"])
        .args(flags)
        .output()?;
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("checkpoint"));
    assert!(!tmp.0.join("stale").exists());
    let out = serve(&tmp, "resume")?
        .args([
            "spend",
            "input",
            "--forest-db",
            "forest",
            "--rpc-batch",
            "13",
        ])
        .args(flags)
        .output()?;
    assert!(out.status.success(), "{out:?}");
    for f in fs::read_dir(tmp.0.join("memory"))? {
        let f = f?;
        assert_eq!(
            fs::read(f.path())?,
            fs::read(tmp.0.join("input").join(f.file_name()))?
        );
    }

    // The three outputs spent by block 168 must all be provable at 167.
    let w: Witness = decode(&fs::read(tmp.0.join("input/00000165.witness"))?)?;
    let block = &w.blocks[0];
    let delta = changes(&block.raw, 168, w.before.tip, w.chain.bip34_height)?;
    let leaves = delta
        .spends
        .into_iter()
        .zip(&block.spent)
        .map(|(key, coin)| hex::encode(coin_leaf(key, coin.height, coin.coinbase, &coin.txout)))
        .collect::<Vec<_>>();
    assert_eq!(leaves.len(), 3);
    let query = |height: &str, hashes: &[String]| {
        Command::new(env!("CARGO_BIN_EXE_doge-utreexo"))
            .arg("forest-proof")
            .arg(&db)
            .arg(height)
            .args(hashes)
            .output()
    };
    let result = query("167", &leaves)?;
    assert!(result.status.success(), "{result:?}");
    let proof: Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(proof["tip"], hex::encode(w.before.tip));
    assert_eq!(proof["num_leaves"], w.before.num_leaves);
    assert_eq!(
        proof["roots"],
        json!(
            w.before
                .roots
                .iter()
                .map(|r| r.map(hex::encode))
                .collect::<Vec<_>>()
        )
    );
    assert_eq!(proof["targets"], json!(block.targets));
    assert_eq!(
        proof["siblings"],
        json!(block.siblings.iter().map(hex::encode).collect::<Vec<_>>())
    );
    assert!(!query("168", &leaves)?.status.success());
    assert!(!query("169", &[])?.status.success());
    assert!(query("0", &[])?.status.success());
    Ok(())
}
