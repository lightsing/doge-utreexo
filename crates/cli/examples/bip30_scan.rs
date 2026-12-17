//! Scan the pinned Dogecoin mainnet prefix from scripts/core_blocks.py.
use doge_utreexo_core::{bip30_candidate as candidate, display, double};
use doge_utreexo_driver::{ANCHOR, GENESIS, HEIGHT};
use planchet_consensus::{BlockRef, DecodeLimits};
use std::{
    collections::BTreeMap,
    io::{self, Read},
};

fn main() -> io::Result<()> {
    let mut r = io::stdin().lock();
    let mut prev = [0; 32];
    let mut ids = Vec::with_capacity(26_000_000);
    let mut counts = BTreeMap::new();
    let mut candidates = vec![];
    let mut raw = vec![];
    for h in 0..=HEIGHT {
        let mut prefix = [0; 8];
        r.read_exact(&mut prefix)?;
        assert_eq!(prefix[..4], h.to_le_bytes());
        let size = u32::from_le_bytes(prefix[4..].try_into().unwrap()) as usize;
        assert!((81..=8_000_000).contains(&size));
        raw.resize(size, 0);
        r.read_exact(&mut raw)?;
        assert_eq!(raw[4..36], prev);
        let block = BlockRef::decode_exact(&raw, DecodeLimits::default()).unwrap();
        prev = block.check_integrity(None).unwrap().to_wire_bytes();
        if h == 0 {
            assert_eq!(display(prev), GENESIS);
        }
        for (pos, tx) in block.transactions().enumerate() {
            assert_eq!(tx.is_coinbase(), pos == 0);
            let id = double(tx.bytes());
            ids.push((id, h));
            if h == 0 || pos != 0 {
                continue;
            }
            let s = tx.inputs().next().unwrap().script_sig();
            if h == HEIGHT {
                assert!(s.starts_with(&[3, 0x8f, 0xc8, 0x0f]));
                continue;
            }
            *counts.entry(s[0]).or_insert(0u64) += 1;
            if let Some(y) = candidate(s, HEIGHT) {
                candidates.push((y, h, id, tx.outputs().map(|o| o.value()).sum::<u64>()));
            }
        }
        if h % 100000 == 0 {
            eprintln!("height {h}, transactions {}", ids.len());
        }
    }
    assert_eq!(display(prev), ANCHOR);
    assert_eq!(r.read(&mut [0])?, 0);
    println!(
        "tip={} blocks={} transactions={} prefix_histogram={counts:?}",
        hex::encode(ANCHOR),
        HEIGHT + 1,
        ids.len()
    );
    candidates.sort_unstable();
    println!(
        "candidates={} through_8388607={}",
        candidates.len(),
        candidates.partition_point(|x| x.0 < 8388608)
    );
    for (y, h, id, value) in candidates.iter().take(20) {
        println!(
            "candidate={y} source={h} txid={} amount_koinu={value}",
            hex::encode(display(*id))
        );
    }
    ids.sort_unstable();
    let mut repeats = 0;
    for pair in ids.windows(2).filter(|w| w[0].0 == w[1].0) {
        repeats += 1;
        println!(
            "repeated={} heights={},{}",
            hex::encode(display(pair[0].0)),
            pair[0].1,
            pair[1].1
        );
    }
    println!("repeat_count={repeats}");
    Ok(())
}

#[test]
fn exact_script_number_prefix() {
    assert_eq!(
        candidate(&[3, 0x90, 0xc8, 0x0f, 0x99], HEIGHT),
        Some(HEIGHT + 1)
    );
    assert_eq!(candidate(&[3, 0x8f, 0xc8, 0x0f], HEIGHT), None);
    assert_eq!(candidate(&[4, 0, 0, 128, 0], HEIGHT), Some(8388608));
    for s in [
        &[4, 0, 0, 1, 0][..],
        &[3, 1, 2, 128],
        &[3, 1],
        &[76, 3, 1, 2, 3],
        &[4, 0, 0, 0, 128],
    ] {
        assert_eq!(candidate(s, HEIGHT), None);
    }
}
