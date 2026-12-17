use doge_utreexo_core::{protocol::*, *};
use doge_utreexo_driver::{Profile, decode_receipt_json, require_anchor};
use std::{fs, process::Command};
#[test]
fn real_spend_is_independent_of_batching() {
    let dir = std::env::temp_dir().join(format!(
        "doge-batches-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let mut baseline = None;
    for n in [168, 84, 31, 1] {
        let out = dir.join(n.to_string());
        let result = Command::new(env!("CARGO_BIN_EXE_doge-utreexo"))
            .arg("spend")
            .arg(&out)
            .args(["--blocks-per-proof", &n.to_string()])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let chunks: usize = fs::read_to_string(out.join("count"))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(chunks, 168usize.div_ceil(n));
        let mut joined = None;
        for i in 0..chunks {
            let w: Witness =
                decode(&fs::read(out.join(format!("{i:08}.witness"))).unwrap()).unwrap();
            let receipt = execute(w.clone()).unwrap();
            assert_eq!(
                receipt,
                decode_receipt_json(&fs::read(out.join(format!("{i:08}.receipt.json"))).unwrap())
                    .unwrap()
            );
            if receipt.after.height == 168 && n == 1 {
                let b = &w.blocks[0];
                assert_eq!((b.spent.len(), b.siblings.len()), (3, 15));
                let mut wrong = w.clone();
                wrong.blocks[0].spent[0].txout[0] ^= 1;
                assert!(execute(wrong).is_err());
                let mut wrong = w.clone();
                wrong.blocks[0].siblings[0][0] ^= 1;
                assert!(execute(wrong).is_err());
                let mut wrong = w.clone();
                wrong.blocks[0].spent.pop();
                assert!(execute(wrong).is_err());
                let mut wrong = w;
                wrong.blocks[0].targets[1] = wrong.blocks[0].targets[0];
                assert!(execute(wrong).is_err());
            }
            joined = Some(match joined {
                None => receipt,
                Some(prev) => Receipt::join(&[prev, receipt]).unwrap(),
            });
        }
        let receipt = joined.unwrap();
        require_anchor(&receipt, Profile::Spend).unwrap();
        let a = &receipt.after;
        assert_eq!((a.live_utxos, a.num_leaves, a.roots.len()), (167, 170, 4));
        assert_eq!(
            hex::encode(a.roots[0].unwrap()),
            "0e4d4195af860b584429d95b05219763a696b55923c57643fd868bd30c55855d"
        );
        assert_eq!(baseline.get_or_insert(receipt.clone()), &receipt);
    }
    fs::remove_dir_all(dir).unwrap();
}
