use super::*;
use doge_utreexo_core::{changes, coin_leaf};
use doge_utreexo_driver::encode_receipt_json;

const TRUSTED: &str = "prefix/00000000.receipt.json";

impl Temp {
    fn cli(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = Command::new(env!("CARGO_BIN_EXE_doge-utreexo"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        match out.status.code() {
            Some(0) => Ok(out.stdout),
            Some(1) => Err(format!("{args:?}: {}", String::from_utf8_lossy(&out.stderr)).into()),
            _ => panic!("{args:?}: {out:?}"),
        }
    }

    fn reject(&self, args: &[&str]) {
        assert!(self.cli(args).is_err(), "unexpected success: {args:?}");
    }

    fn round_trip(&self, profile: &str) -> Result<Vec<u8>> {
        self.cli(&[
            profile,
            "prefix",
            "--forest-db",
            "source",
            "--blocks-per-proof",
            "168",
        ])?;
        self.cli(&["snapshot", "export", "source", "snap"])?;
        self.cli(&["snapshot", "verify", "snap", TRUSTED])?;
        self.cli(&["snapshot", "import", "snap", TRUSTED, "restored"])?;
        self.cli(&["snapshot", "export", "restored", "copy"])?;
        let frame = fs::read(self.0.join("snap"))?;
        assert_eq!(
            zstd::decode_all(frame.as_slice())?,
            zstd::decode_all(fs::File::open(self.0.join("copy"))?)?
        );
        Ok(frame)
    }
}

#[test]
fn imported_history_starts_at_snapshot_and_resumes_through_spends() -> Result<()> {
    let tmp = Temp::new()?;
    let mut flags = vec!["--after", "166", "--blocks-per-proof", "1"];
    tmp.prepare("replay", "spend", &flags)?;
    let first = decode_receipt_json(&fs::read(tmp.0.join("replay/00000000.receipt.json"))?)?;
    let original = tmp.round_trip(&format!("166@{}", hex::encode(first.before.tip)))?;

    let db = tmp.0.join("restored");
    flags.extend(["--forest-db", db.to_str().unwrap()]);
    tmp.prepare("resumed", "spend", &flags)?;
    for entry in fs::read_dir(tmp.0.join("replay"))? {
        let entry = entry?;
        let name = entry.file_name();
        assert_eq!(
            fs::read(entry.path())?,
            fs::read(tmp.0.join("resumed").join(&name))?,
            "{name:?}"
        );
    }

    // A coin spent at 168 must still have its original proof at the imported height.
    let w: Witness = decode(&fs::read(tmp.0.join("replay/00000001.witness"))?)?;
    let block = &w.blocks[0];
    let delta = changes(&block.raw, 168, w.before.tip, w.chain.bip34_height)?;
    assert_eq!(block.spent.len(), 3);
    let coin = &block.spent[0];
    let leaf = hex::encode(coin_leaf(
        delta.spends[0],
        coin.height,
        coin.coinbase,
        &coin.txout,
    ));
    assert_eq!(
        tmp.cli(&["forest-proof", "source", "166", &leaf])?,
        tmp.cli(&["forest-proof", "restored", "166", &leaf])?
    );
    tmp.reject(&["forest-proof", "restored", "165"]);
    tmp.reject(&["forest-proof", "restored", "168", &leaf]);

    // The file and database now represent different heights. Neither may be replaced.
    tmp.reject(&["snapshot", "export", "restored", "snap"]);
    assert_eq!(fs::read(tmp.0.join("snap"))?, original);
    tmp.reject(&["snapshot", "import", "snap", TRUSTED, "restored"]);
    tmp.cli(&["forest-proof", "restored", "168"])?;
    Ok(())
}

#[test]
fn verify_and_import_reject_wrong_receipts_and_corrupt_snapshots() -> Result<()> {
    let tmp = Temp::new()?;
    // Exercise a forest with promoted leaves and fewer live coins than insertions.
    let frame = tmp.round_trip("spend")?;
    let reject = |file: &str, receipt: &str| {
        tmp.reject(&["snapshot", "verify", file, receipt]);
        tmp.reject(&["snapshot", "import", file, receipt, "bad-db"]);
        assert!(!tmp.0.join("bad-db").exists());
    };

    // Recompute each statement so the receipt itself remains valid.
    let mut tip = decode_receipt_json(&fs::read(tmp.0.join(TRUSTED))?)?;
    let mut root = tip.clone();
    tip.after.tip[0] ^= 1;
    root.after.roots[0].as_mut().unwrap()[0] ^= 1;
    for (name, receipt) in [("wrong-tip", tip), ("wrong-root", root)] {
        fs::write(tmp.0.join(name), encode_receipt_json(&receipt)?)?;
        reject("snap", name);
    }

    let mut extra = zstd::decode_all(frame.as_slice())?;
    let mut topology = extra.clone();
    topology[104] ^= 1; // Turn the first branch after the header into a leaf.
    let mut coin = extra.clone();
    *coin.last_mut().unwrap() ^= 1; // Change the last output script, preserving its length.
    extra.push(0);
    let empty_frame = zstd::encode_all(&[][..], 1)?;
    for (name, bytes) in [
        ("truncated", frame[..frame.len() - 1].to_vec()),
        ("garbage", [frame.as_slice(), b"junk"].concat()),
        ("extra-frame", [frame, empty_frame].concat()),
        ("extra-record-data", zstd::encode_all(extra.as_slice(), 1)?),
        ("topology", zstd::encode_all(topology.as_slice(), 1)?),
        ("coin", zstd::encode_all(coin.as_slice(), 1)?),
    ] {
        fs::write(tmp.0.join(name), bytes)?;
        reject(name, TRUSTED);
    }
    Ok(())
}
