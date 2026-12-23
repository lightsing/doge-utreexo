use super::*;
use forest_store::{forest::PreorderNode, node_hash::AccumulatorHash};
use planchet_consensus::compact_size::decode_compact_size;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Seek, Write},
};
use tempfile::{NamedTempFile, TempDir, TempPath};
use zstd::stream::{Decoder, Encoder};

#[cfg(test)]
mod tests;

const HEADER_SIZE: usize = 104;
const MAX_RECEIPT: u64 = 64 * 1024;
const MAX_SCRIPT: usize = 10_000;
const MAX_TXOUT: usize = 8 + 3 + MAX_SCRIPT;

pub(super) fn run(args: &[String]) -> Res<()> {
    const USAGE: &str = "usage: snapshot export DB FILE | snapshot verify FILE RECEIPT | \
        snapshot import FILE RECEIPT NEW_DB";
    let state = match args {
        [cmd, db, file] if cmd == "export" => export(Path::new(db), Path::new(file))?,
        [cmd, file, receipt] if cmd == "verify" => {
            Snapshot::open(Path::new(file), Path::new(receipt))?.verify()?
        }
        [cmd, file, receipt, dir] if cmd == "import" => {
            Snapshot::open(Path::new(file), Path::new(receipt))?.import(Path::new(dir))?
        }
        _ => return Err(USAGE.into()),
    };
    println!(
        "snapshot={} height={} tip={} num_leaves={} live_utxos={}",
        args[0],
        state.height,
        hex::encode(state.tip),
        state.num_leaves,
        state.live_utxos
    );
    Ok(())
}

// Encode the trusted endpoint for a byte-for-byte comparison before using
// any counts. The only information about the peaks in the header is emptiness.
fn header(chain: Chain, state: &State) -> [u8; HEADER_SIZE] {
    let mut mask = 0u64;
    for (i, root) in state.roots.iter().enumerate() {
        mask |= u64::from(root.is_none()) << i;
    }
    let mut bytes = [0; HEADER_SIZE];
    bytes[..8].copy_from_slice(b"DOGESNP1");
    bytes[8..40].copy_from_slice(&chain.genesis);
    bytes[40..44].copy_from_slice(&chain.bip34_height.to_le_bytes());
    bytes[44..48].copy_from_slice(&state.height.to_le_bytes());
    bytes[48..80].copy_from_slice(&state.tip);
    bytes[80..88].copy_from_slice(&state.num_leaves.to_le_bytes());
    bytes[88..96].copy_from_slice(&mask.to_le_bytes());
    bytes[96..].copy_from_slice(&state.live_utxos.to_le_bytes());
    bytes
}

fn live_peaks(state: &State) -> impl Iterator<Item = (u32, &Hash)> {
    (0..63)
        .rev()
        .filter(|i| state.num_leaves & (1 << i) != 0)
        .zip(&state.roots)
        .filter_map(|(row, root)| root.as_ref().map(|hash| (row, hash)))
}

fn node_count(state: &State) -> Res<usize> {
    // State::check has already validated the root count. Each occupied
    // peak contributes between one and 2^row records, even after promotion.
    let mut capacity = 0u64;
    let mut trees = 0;
    for (row, _) in live_peaks(state) {
        capacity += 1 << row;
        trees += 1;
    }
    if state.num_leaves > 1 << 62 || !(trees..=capacity).contains(&state.live_utxos) {
        return Err("invalid snapshot counts".into());
    }
    Ok(usize::try_from(2 * state.live_utxos - trees)?)
}

// A promoted leaf may end a subtree early. A branch at row zero would
// exceed that peak's original capacity. Recursion is bounded by the row.
fn check_peaks(state: &State, topology: &[u8], mut leaf: impl FnMut() -> Res<Leaf>) -> Res<()> {
    fn tree(
        row: u32,
        bits: &mut impl Iterator<Item = bool>,
        leaf: &mut impl FnMut() -> Res<Leaf>,
    ) -> Res<Leaf> {
        if bits.next().ok_or("short snapshot topology")? {
            return leaf();
        }
        let child = row.checked_sub(1).ok_or("snapshot tree too deep")?;
        let left = tree(child, bits, leaf)?;
        let right = tree(child, bits, leaf)?;
        Ok(Leaf::parent_hash(&left, &right))
    }

    let mut bits = topology_bits(topology, node_count(state)?);
    for (row, expected) in live_peaks(state) {
        if tree(row, &mut bits, &mut leaf)? != Leaf::Some(*expected) {
            return Err("snapshot peak mismatch".into());
        }
    }
    if bits.next().is_some() {
        return Err("trailing snapshot topology".into());
    }
    Ok(())
}

fn topology_bits(bytes: &[u8], count: usize) -> impl Iterator<Item = bool> {
    (0..count).map(move |i| bytes[i / 8] & (1 << (i % 8)) != 0)
}

// Keep the exact Postcard bytes for MDBX. All three varints fit in a u32,
// and a nonminimal encoding must not create a second spelling of an outpoint.
fn varint(input: &mut impl Read, raw: &mut Vec<u8>) -> Res<u32> {
    let mut value = 0;
    for shift in (0..=28).step_by(7) {
        let mut byte = [0];
        input.read_exact(&mut byte)?;
        let b = byte[0];
        if (shift == 28 && b > 15) || (shift != 0 && b == 0) {
            return Err("invalid snapshot varint".into());
        }
        raw.push(b);
        value |= u32::from(b & 0x7f) << shift;
        if b < 128 {
            return Ok(value);
        }
    }
    Err("invalid snapshot varint".into())
}

fn record(input: &mut impl Read, raw: &mut Vec<u8>, height: u32) -> Res<(Key, usize, Hash)> {
    let mut txid = [0; 32];
    input.read_exact(&mut txid)?;
    raw.clear();
    raw.extend_from_slice(&txid);
    let key = (txid, varint(input, raw)?);
    let key_len = raw.len();
    let created = varint(input, raw)?;
    let mut flag = [0];
    input.read_exact(&mut flag)?;
    raw.push(flag[0]);
    let len = varint(input, raw)? as usize;
    if created > height || flag[0] > 1 || !(9..=MAX_TXOUT).contains(&len) {
        return Err("invalid snapshot coin".into());
    }
    let start = raw.len();
    raw.resize(start + len, 0);
    let txout = &mut raw[start..];
    input.read_exact(txout)?;
    let (size, prefix) = decode_compact_size(&txout[8..], MAX_SCRIPT as u64)
        .map_err(|_| "invalid snapshot script length")?;
    let script = &txout[8 + prefix..];
    if script.len() != size as usize || unspendable(script) {
        return Err("invalid snapshot output".into());
    }
    Ok((key, key_len, coin_leaf(key, created, flag[0] == 1, txout)))
}

fn output_parent(path: &Path) -> Res<&Path> {
    if path.try_exists()? {
        return Err(format!("output already exists: {}", path.display()).into());
    }
    path.parent()
        .ok_or_else(|| "missing output directory".into())
}

fn export(dir: &Path, file: &Path) -> Res<State> {
    let mut tmp = NamedTempFile::new_in(output_parent(file)?)?;
    let db = database(dir, Mode::ReadOnly)?;
    let txn = db.begin_ro_txn()?;
    let (chain, state) = read_head(&txn)?;
    let count = node_count(&state)?;
    let live = usize::try_from(state.live_utxos)?;
    let mut topology = Vec::new();
    topology.try_reserve_exact(count.div_ceil(8))?;
    topology.resize(count.div_ceil(8), 0u8);
    let mut hashes = Vec::new();
    hashes.try_reserve_exact(live)?;
    let mut pos = 0;
    with_forest_at(&txn, u64::from(state.height), |forest| {
        forest.visit_preorder(|node| {
            if let PreorderNode::EmptyRoot = node {
                return Ok(());
            }
            if pos >= count {
                return Err("excess forest nodes".into());
            }
            if let PreorderNode::Leaf(leaf) = node {
                if hashes.len() == live {
                    return Err("excess forest leaves".into());
                }
                topology[pos / 8] |= 1 << (pos % 8);
                hashes.push(hash(leaf)?);
            }
            pos += 1;
            Ok(())
        })
    })?;
    if pos != count || hashes.len() != live {
        return Err("forest size mismatch".into());
    }

    // Index the traversal once. The coin table is ordered by outpoint, so
    // scatter borrowed slices from the same pinned read transaction.
    let mut order = HashMap::new();
    order.try_reserve(live)?;
    let mut hashes = hashes.into_iter();
    check_peaks(&state, &topology, || {
        let hash = hashes.next().ok_or("missing forest leaf")?;
        if order.insert(hash, order.len()).is_some() {
            return Err("duplicate forest leaf".into());
        }
        Ok(Leaf::Some(hash))
    })?;
    drop(hashes);
    let mut records = Vec::new();
    records.try_reserve_exact(live)?;
    records.resize_with(live, || None);
    let coins = txn.open_table(Some(COINS))?;
    let mut cursor = txn.cursor(&coins)?;
    let mut raw = Vec::new();
    for entry in cursor.iter_start::<Cow<[u8]>, Cow<[u8]>>() {
        let (key, coin) = entry?;
        let (_, split, leaf) = record(
            &mut key.as_ref().chain(coin.as_ref()),
            &mut raw,
            state.height,
        )?;
        if split != key.len() || raw.len() - split != coin.len() {
            return Err("invalid coin table record".into());
        }
        let index = order.remove(&leaf).ok_or("coin missing from forest")?;
        records[index] = Some((key, coin));
    }
    drop(order);

    let mut encoder = Encoder::new(&mut tmp, 3)?;
    encoder.include_checksum(true)?;
    let mut writer = BufWriter::with_capacity(256 * 1024, encoder);
    writer.write_all(&header(chain, &state))?;
    writer.write_all(&topology)?;
    for record in records {
        let (key, coin) = record.ok_or("forest leaf missing from coin table")?;
        writer.write_all(&key)?;
        writer.write_all(&coin)?;
    }
    writer.into_inner().map_err(|e| e.into_error())?.finish()?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(file)?;
    Ok(state)
}

struct Snapshot {
    chain: Chain,
    state: State,
    topology: Vec<u8>,
    records: BufReader<Decoder<'static, BufReader<File>>>,
}

impl Snapshot {
    fn open(file: &Path, receipt: &Path) -> Res<Self> {
        let mut bytes = Vec::new();
        File::open(receipt)?
            .take(MAX_RECEIPT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_RECEIPT {
            return Err("oversize snapshot receipt".into());
        }
        let trusted = doge_utreexo_driver::decode_receipt_json(&bytes)
            .map_err(|e| format!("invalid snapshot receipt: {e}"))?;
        trusted.check_range()?;
        Self::read(File::open(file)?, trusted.chain, trusted.after)
    }

    fn read(file: File, chain: Chain, state: State) -> Res<Self> {
        let mut decoder = Decoder::new(file)?.single_frame();
        decoder.window_log_max(27)?;
        let mut records = BufReader::with_capacity(256 * 1024, decoder);
        let mut actual = [0; HEADER_SIZE];
        records.read_exact(&mut actual)?;
        if actual != header(chain, &state) {
            return Err("snapshot header does not match receipt".into());
        }
        let count = node_count(&state)?;
        let size = count.div_ceil(8);
        let mut topology = Vec::new();
        records
            .by_ref()
            .take(size as u64)
            .read_to_end(&mut topology)?;
        if topology.len() != size || (count % 8 != 0 && topology[size - 1] >> (count % 8) != 0) {
            return Err("truncated snapshot topology or nonzero padding".into());
        }
        Ok(Self {
            chain,
            state,
            topology,
            records,
        })
    }

    fn finish(&mut self) -> Res<()> {
        // Force zstd to consume the footer, then check its buffered input
        // for extra frames (including empty ones) or other trailing bytes.
        if !self.records.fill_buf()?.is_empty()
            || !self.records.get_mut().get_mut().fill_buf()?.is_empty()
        {
            return Err("trailing snapshot data".into());
        }
        Ok(())
    }

    fn authenticate(&mut self, mut on_leaf: impl FnMut(Hash)) -> Res<()> {
        let mut seen = HashSet::new();
        seen.try_reserve(usize::try_from(self.state.live_utxos)?)?;
        let mut raw = Vec::new();
        check_peaks(&self.state, &self.topology, || {
            let (key, _, hash) = record(&mut self.records, &mut raw, self.state.height)?;
            if !seen.insert(key) {
                return Err("duplicate snapshot outpoint".into());
            }
            on_leaf(hash);
            Ok(Leaf::Some(hash))
        })?;
        self.finish()
    }

    fn verify(mut self) -> Res<State> {
        self.authenticate(|_| {})?;
        Ok(self.state)
    }

    fn rewind(self) -> Res<Self> {
        let mut file = self.records.into_inner().finish().into_inner();
        file.rewind()?;
        let replay = Self::read(file, self.chain, self.state)?;
        if replay.topology != self.topology {
            return Err("snapshot topology changed between passes".into());
        }
        Ok(replay)
    }

    fn import(mut self, dir: &Path) -> Res<State> {
        let parent = output_parent(dir)?;
        // Authenticate the entire stream before allowing compressed input
        // to expand into MDBX. Reuse the ordered leaves for forest restore.
        let mut hashes = Vec::new();
        hashes.try_reserve_exact(usize::try_from(self.state.live_utxos)?)?;
        self.authenticate(|hash| hashes.push(hash))?;
        let mut replay = self.rewind()?;
        let tmp = TempDir::new_in(parent)?;
        let db = Database::open_with_options(
            tmp.path(),
            DatabaseOptions {
                mode: Mode::ReadWrite(ReadWriteOptions {
                    max_size: Some(1 << 40),
                    ..Default::default()
                }),
                max_tables: Some(4),
                // Restore is one large nested transaction. Allow up to 5 GiB
                // of dirty pages before spilling, independent of host RAM.
                page_size: Some(libmdbx::PageSize::Set(4096)),
                txn_dp_limit: Some(5 * 1024 * 1024 / 4),
                ..Default::default()
            },
        )?;
        replay.load_coins(&db, &hashes)?;
        replay.finish()?;
        replay.restore(&db, hashes)?;
        // Apply the same checks as a resumed archive, including the final
        // table count and the block hash recorded by with_block.
        let (chain, state) = read_head(&db.begin_ro_txn()?)?;
        if chain != replay.chain || state != replay.state {
            return Err("imported forest head does not match receipt".into());
        }
        drop(db);
        // Retain the TempDir cleanup guard until the no-replace rename
        // succeeds. A platform without directory no-replace support fails closed.
        TempPath::try_from_path(tmp.path())?.persist_noclobber(dir)?;
        let _ = tmp.keep();
        Ok(replay.state)
    }

    // Commit only to the private staging database. No outer writes are
    // permitted while with_block owns its nested transaction.
    fn load_coins(&mut self, db: &Database<NoWriteMap>, mut hashes: &[Hash]) -> Res<()> {
        const BATCH_BYTES: usize = 256 * 1024 * 1024;
        let mut raw = Vec::new();
        loop {
            let txn = db.begin_rw_txn()?;
            let coins = txn.create_table(Some(COINS), TableFlags::empty())?;
            let mut bytes = 0;
            while !hashes.is_empty() && bytes < BATCH_BYTES {
                let (_, split, hash) = record(&mut self.records, &mut raw, self.state.height)?;
                // The open file can still be modified in place after authentication.
                if hash != hashes[0] {
                    return Err("snapshot coin changed between passes".into());
                }
                hashes = &hashes[1..];
                let (key, coin) = raw.split_at(split);
                txn.put(&coins, key, coin, WriteFlags::NO_OVERWRITE)?;
                bytes += raw.len();
            }
            txn.commit()?;
            if hashes.is_empty() {
                return Ok(());
            }
        }
    }

    fn restore(&self, db: &Database<NoWriteMap>, hashes: Vec<Hash>) -> Res<()> {
        let state = &self.state;
        let mut peaks = state.roots.iter();
        let mut bits = topology_bits(&self.topology, node_count(state)?);
        let mut leaves = hashes.into_iter();
        let mut txn = db.begin_rw_txn()?;
        with_block(&mut txn, u64::from(state.height), state.tip, |forest| {
            // Count unfilled child slots to inject empty roots between
            // trees without consuming a topology bit for them.
            let mut pending = 0usize;
            forest.restore_preorder(state.num_leaves, || {
                if pending == 0 {
                    if peaks.next().ok_or("missing snapshot root")?.is_none() {
                        return Ok(PreorderNode::EmptyRoot);
                    }
                    pending = 1;
                }
                if bits.next().ok_or("short snapshot topology")? {
                    pending -= 1;
                    let hash = leaves.next().ok_or("missing snapshot leaf")?;
                    Ok(PreorderNode::Leaf(Leaf::Some(hash)))
                } else {
                    pending += 1;
                    Ok(PreorderNode::Branch)
                }
            })?;
            if pending != 0
                || peaks.next().is_some()
                || bits.next().is_some()
                || leaves.next().is_some()
                || forest.leaves != state.num_leaves
                || roots(forest.root_hashes()?)? != state.roots
            {
                return Err("restored snapshot does not match receipt".into());
            }
            Ok(())
        })?;
        let head = txn.create_table(Some(HEAD), TableFlags::empty())?;
        txn.put(
            &head,
            STATE,
            encode(&(self.chain, state)),
            WriteFlags::NO_OVERWRITE,
        )?;
        txn.commit()?;
        Ok(())
    }
}
