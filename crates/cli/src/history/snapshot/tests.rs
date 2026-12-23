use super::*;
use doge_utreexo_driver::encode_receipt_json;
use std::fs;

// Three peaks with capacities 8, 4 and 1. The first holds ((a,b),c),
// the middle is empty and the last holds d. Key order differs from preorder.
fn fixture(duplicate: bool) -> (Receipt, Vec<u8>) {
    let chain = Chain {
        genesis: std::array::from_fn(|i| i as u8),
        bip34_height: 800,
    };
    let tip: Hash = std::array::from_fn(|i| 255 - i as u8);
    let mut data = b"DOGESNP1".to_vec();
    data.extend(chain.genesis);
    data.extend(800u32.to_le_bytes());
    data.extend(513u32.to_le_bytes());
    data.extend(tip);
    data.extend(13u64.to_le_bytes());
    data.extend(2u64.to_le_bytes());
    data.extend(4u64.to_le_bytes());
    data.push(0b0011_1100);
    let [a, b, c, d] = [4u8, 3, 2, 1].map(|n| {
        let id = if duplicate && n == 3 { 4 } else { n };
        let key: Key = ([id; 32], 128);
        let mut txout = u64::from(n).to_le_bytes().to_vec();
        txout.push(128);
        txout.extend([0x51; 128]);
        let coin = Coin {
            height: 512,
            coinbase: n == 4,
            txout,
        };
        data.extend(encode(&key));
        data.extend(encode(&coin));
        Leaf::Some(*coin.leaf(key))
    });
    let root = Leaf::parent_hash(&Leaf::parent_hash(&a, &b), &c);
    let receipt = Receipt {
        chain,
        before: State::genesis(chain.genesis),
        after: State {
            height: 513,
            tip,
            num_leaves: 13,
            live_utxos: 4,
            roots: vec![Some(*root), None, Some(*d)],
        },
        bip30_safe_until: NO_BIP30_MATCH,
    };
    (receipt, data)
}

fn open(dir: &Path, receipt: &Receipt, compressed: &[u8]) -> Res<Snapshot> {
    let json = dir.join("receipt");
    let file = dir.join("snapshot");
    fs::write(&json, encode_receipt_json(receipt).unwrap())?;
    fs::write(&file, compressed)?;
    Snapshot::open(&file, &json)
}

#[test]
fn round_trip_at_checkpoint_only() -> Res<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let db = dir.join("db");
    let out = dir.join("export");
    let (receipt, data) = fixture(false);
    let compressed = zstd::encode_all(&data[..], 1)?;
    assert_eq!(open(dir, &receipt, &compressed)?.verify()?, receipt.after);
    assert_eq!(
        open(dir, &receipt, &compressed)?.import(&db)?,
        receipt.after
    );
    {
        let (archive, state) = Archive::open(&db, receipt.chain, receipt.after.height)?;
        assert_eq!(state, receipt.after);
        let txn = archive.0.begin_ro_txn()?;
        assert!(block_hash(&txn, 0).is_err());
        assert!(block_hash(&txn, 512).is_err());
        assert_eq!(block_hash(&txn, 513)?, state.tip);
    }
    export(&db, &out)?;
    assert_eq!(zstd::decode_all(File::open(&out)?)?, data);
    assert_eq!(
        Snapshot::open(&out, &dir.join("receipt"))?.verify()?,
        receipt.after
    );
    assert!(export(&db, &out).is_err());
    assert!(open(dir, &receipt, &compressed)?.import(&db).is_err());
    assert_eq!(zstd::decode_all(File::open(&out)?)?, data);
    Ok(())
}

#[test]
fn fully_spent_forest_has_no_topology_or_records() -> Res<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (mut receipt, mut data) = fixture(false);
    receipt.after.roots.fill(None);
    receipt.after.live_utxos = 0;
    data.truncate(88);
    data.extend(7u64.to_le_bytes());
    data.extend(0u64.to_le_bytes());
    let compressed = zstd::encode_all(&data[..], 1)?;
    assert_eq!(open(dir, &receipt, &compressed)?.verify()?, receipt.after);
    let db = dir.join("empty");
    open(dir, &receipt, &compressed)?.import(&db)?;
    let out = dir.join("export");
    export(&db, &out)?;
    assert_eq!(zstd::decode_all(File::open(out)?)?, data);
    Ok(())
}

#[test]
fn varints_must_be_minimal_and_fit_u32() -> Res<()> {
    for value in [0u32, 127, 128, 16_384, u32::MAX] {
        let encoded = encode(&value);
        let mut bytes = Vec::new();
        assert_eq!(varint(&mut encoded.as_slice(), &mut bytes)?, value);
        assert_eq!(bytes, encoded);
    }
    for mut bytes in [
        &[0x80][..],
        &[0x80, 0],
        &[0xff, 0xff, 0xff, 0xff, 16],
        &[0x80; 6],
    ] {
        assert!(varint(&mut bytes, &mut Vec::new()).is_err());
    }
    Ok(())
}

#[test]
fn reject_wrong_peaks_and_duplicate_keys_without_publishing() -> Res<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    for duplicate in [false, true] {
        let (mut receipt, data) = fixture(duplicate);
        if !duplicate {
            receipt.after.roots[0] = Some([99; 32]);
        }
        let compressed = zstd::encode_all(&data[..], 1)?;
        assert!(open(dir, &receipt, &compressed)?.verify().is_err());
        assert!(
            open(dir, &receipt, &compressed)?
                .import(&dir.join("db"))
                .is_err()
        );
        assert_eq!(dir.read_dir()?.count(), 2);
    }
    Ok(())
}

#[test]
fn import_authenticates_before_creating_staging_directory() -> Res<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    // Any attempt to create the staging directory would fail with an I/O error.
    let db = dir.join("missing/db");
    let (mut receipt, data) = fixture(false);
    let mut frame = zstd::encode_all(&data[..], 1)?;
    frame.push(0);
    let err = open(dir, &receipt, &frame)?.import(&db).unwrap_err();
    assert_eq!(err.to_string(), "trailing snapshot data");

    frame.pop();
    receipt.after.roots[0] = Some([99; 32]);
    let err = open(dir, &receipt, &frame)?.import(&db).unwrap_err();
    assert_eq!(err.to_string(), "snapshot peak mismatch");
    Ok(())
}

#[test]
fn import_rejects_coin_changed_in_place_between_passes() -> Res<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (receipt, mut data) = fixture(false);
    let mut snapshot = open(dir, &receipt, &zstd::encode_all(&data[..], 1)?)?;
    let mut hashes = Vec::new();
    snapshot.authenticate(|hash| hashes.push(hash))?;

    // Replay the first of four equal-sized records in the last slot.
    // A write before the hash check would hit MDBX's NO_OVERWRITE error.
    let records = &mut data[HEADER_SIZE + 1..];
    let size = records.len() / 4;
    records.copy_within(..size, 3 * size);
    fs::write(dir.join("snapshot"), zstd::encode_all(&data[..], 1)?)?;
    let staging = tempfile::tempdir()?;
    let db = Database::open_with_options(
        staging.path(),
        DatabaseOptions {
            max_tables: Some(4),
            ..Default::default()
        },
    )?;
    let err = snapshot.rewind()?.load_coins(&db, &hashes).unwrap_err();
    assert_eq!(err.to_string(), "snapshot coin changed between passes");
    Ok(())
}

#[test]
fn reject_noncanonical_or_truncated_streams() -> Res<()> {
    let tmp = tempfile::tempdir()?;
    let (receipt, data) = fixture(false);
    let rejected = |bytes: &[u8]| {
        open(tmp.path(), &receipt, bytes)
            .and_then(Snapshot::verify)
            .is_err()
    };
    for (offset, mask) in [
        (0, 1),
        (8, 1),
        (40, 1),
        (44, 1),
        (48, 1),
        (80, 1),
        (88, 8),
        (96, 1),
        (104, 0x80),   // padding
        (104, 0x3c),   // branches below row zero
        (105 + 33, 1), // nonminimal vout
        (105 + 36, 2), // invalid boolean
    ] {
        let mut bad = data.clone();
        bad[offset] ^= mask;
        assert!(rejected(&zstd::encode_all(&bad[..], 1)?), "offset {offset}");
    }
    let mut extra = data.clone();
    extra.push(0);
    assert!(rejected(&zstd::encode_all(&extra[..], 1)?));
    assert!(rejected(&zstd::encode_all(&data[..data.len() - 1], 1)?));
    let frame = zstd::encode_all(&data[..], 1)?;
    assert!(rejected(&frame[..frame.len() - 1]));
    let mut suffix = frame.clone();
    suffix.push(0);
    assert!(rejected(&suffix));
    let mut two = frame;
    two.extend(zstd::encode_all(&[][..], 1)?);
    assert!(rejected(&two));
    Ok(())
}
