//! Streaming reduction over consecutive batches of complete blocks.
use doge_utreexo_core::{Hash, Receipt, State, Witness, execute, protocol::*};
mod archive;
mod receipt;
pub use receipt::{decode_receipt_json, encode_receipt_json};
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
    time::Instant,
};
mod profile;
mod progress;
pub use profile::{ANCHOR, GENESIS, HEIGHT, MAINNET, Profile, require_anchor};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub trait Engine {
    fn program(&self) -> Program;
    /// Produce a recursive proof. Children are supplied in left-to-right order.
    fn prove(&mut self, input: Vec<u8>, children: Vec<Vec<u8>>) -> Result<Vec<u8>>;
    /// A backend may signal a guest resource failure for a multi-block job.
    /// Verification errors and failed joins must never take this path.
    fn can_split(&self, _error: &(dyn std::error::Error + 'static)) -> bool {
        false
    }
    /// Verify the proof against the local program and compare all public bytes.
    fn verify(&self, proof: &[u8], seal: Hash) -> Result<()>;
}

struct Node {
    receipt: Receipt,
    proof: Vec<u8>,
}

fn prove(
    engine: &mut impl Engine,
    job: Job,
    seal: Hash,
    children: Vec<Vec<u8>>,
) -> Result<Vec<u8>> {
    let program = engine.program();
    let label = match &job {
        Job::Blocks(_) => "blocks",
        Job::Join(_) => "join",
    };
    let request = Request { program, job };
    let data = encode(&request);
    let len = data.len();
    let start = Instant::now();
    let proof = match engine.prove(data, children) {
        Ok(proof) => proof,
        Err(error) => {
            if let Job::Blocks(w) = request.job
                && w.blocks.len() > 1
                && engine.can_split(error.as_ref())
            {
                eprintln!("retrying {} blocks in halves: {error}", w.blocks.len());
                return split_batch(engine, *w, seal);
            }
            return Err(error);
        }
    };
    let proving = start.elapsed();
    let start = Instant::now();
    engine.verify(&proof, seal)?;
    println!(
        "step={label} input_bytes={len} proof_bytes={} prove_ms={:.2} verify_ms={:.2}",
        proof.len(),
        proving.as_secs_f64() * 1e3,
        start.elapsed().as_secs_f64() * 1e3
    );
    Ok(proof)
}

// Recompute both receipts natively before retrying. This also rejects invalid
// witnesses and checks the whole interval (including its BIP30 minimum).
fn split_batch(engine: &mut impl Engine, mut left: Witness, seal: Hash) -> Result<Vec<u8>> {
    let blocks = left.blocks.split_off(left.blocks.len() / 2);
    let first = execute(left.clone())?;
    let right = Witness {
        chain: left.chain,
        before: first.after.clone(),
        blocks,
    };
    let second = execute(right.clone())?;
    let receipts = vec![first, second];
    if Receipt::join(&receipts)?.seal(engine.program()) != seal {
        return Err("split witness does not match input receipt".into());
    }
    let mut children = Vec::new();
    for (w, receipt) in [left, right].into_iter().zip(&receipts) {
        let expected = receipt.seal(engine.program());
        children.push(prove(engine, Job::Blocks(Box::new(w)), expected, vec![])?);
    }
    prove(engine, Job::Join(receipts), seal, children)
}

fn join(engine: &mut impl Engine, nodes: Vec<Node>) -> Result<Node> {
    let (receipts, proofs): (Vec<_>, Vec<_>) = nodes
        .into_iter()
        .map(|node| (node.receipt, node.proof))
        .unzip();
    let receipt = Receipt::join(&receipts)?;
    let seal = receipt.seal(engine.program());
    let proof = prove(engine, Job::Join(receipts), seal, proofs)?;
    Ok(Node { receipt, proof })
}

fn input_receipt(dir: &Path, i: u32) -> Result<Receipt> {
    decode_receipt_json(&bounded(
        &dir.join(format!("{i:08}.receipt.json")),
        64 * 1024,
    )?)
}

fn prove_input(engine: &mut impl Engine, dir: &Path, i: u32, receipt: Receipt) -> Result<Node> {
    let witness = decode(&fs::read(dir.join(format!("{i:08}.witness")))?)?;
    let seal = receipt.seal(engine.program());
    let proof = prove(engine, Job::Blocks(witness), seal, Vec::new())?;
    Ok(Node { receipt, proof })
}

fn reduce(
    engine: &mut impl Engine,
    profile: Profile,
    dir: &Path,
    progress: Option<&Path>,
    archive: Option<&Path>,
    prefix: Option<Node>,
) -> Result<Node> {
    let count: u32 = fs::read_to_string(dir.join("count"))?.trim().parse()?;
    let initial = prefix.as_ref().map_or_else(
        || State::genesis(profile.chain().genesis),
        |n| n.receipt.after.clone(),
    );
    if count == 0
        || prefix
            .as_ref()
            .is_some_and(|n| n.receipt.chain != profile.chain())
        || input_receipt(dir, 0)?.before != initial
        || (
            input_receipt(dir, count - 1)?.after.height,
            input_receipt(dir, count - 1)?.after.tip,
        ) != profile.target()
    {
        return Err("wrong input endpoints".into());
    }
    if let Some(path) = archive {
        return archive::reduce(
            engine,
            profile,
            dir,
            path,
            prefix,
            archive::Batches::Complete(count),
        );
    }
    let pending = if let Some(path) = progress {
        progress::restore(path, dir, count, profile, engine)?
    } else {
        Vec::new()
    };
    let mut state = pending
        .iter()
        .flatten()
        .next()
        .map_or(initial, |node| node.receipt.after.clone());
    let root = ordered_tree(
        engine,
        count,
        pending,
        prefix,
        |engine, i| {
            let receipt = input_receipt(dir, i)?;
            if receipt.chain != profile.chain() || receipt.before != state {
                return Err("wrong input order".into());
            }
            state = receipt.after.clone();
            prove_input(engine, dir, i, receipt)
        },
        join,
        |done, node| progress.map_or(Ok(()), |dir| progress::persist(dir, done, node)),
    )?;
    require_anchor(&root.receipt, profile)?;
    Ok(root)
}

// Keep binary carries for checkpointing. Join the optional prior proof and
// all remaining subtrees in chronological order once the stream ends.
fn ordered_tree<C, T>(
    context: &mut C,
    count: u32,
    mut pending: Vec<Option<T>>,
    prefix: Option<T>,
    mut leaf: impl FnMut(&mut C, u32) -> Result<T>,
    mut merge: impl FnMut(&mut C, Vec<T>) -> Result<T>,
    mut persist: impl FnMut(u32, &T) -> Result<()>,
) -> Result<T> {
    let start = pending
        .iter()
        .rev()
        .fold(0u32, |n, item| (n << 1) | u32::from(item.is_some()));
    for i in start..count {
        let mut carry = leaf(context, i)?;
        let level = i.trailing_ones() as usize;
        for slot in &mut pending[..level] {
            carry = merge(
                context,
                vec![slot.take().expect("occupied carry bit"), carry],
            )?;
        }
        if level == pending.len() {
            pending.push(None)
        }
        persist(i + 1, &carry)?;
        pending[level] = Some(carry);
    }
    let mut remaining: Vec<_> = prefix
        .into_iter()
        .chain(pending.into_iter().rev().flatten())
        .collect();
    if remaining.len() < 2 {
        return remaining.pop().ok_or_else(|| "no proofs".into());
    }
    merge(context, remaining)
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err("oversize proof package".into());
    }
    Ok(buf)
}

// Publish the proof and its sidecar together. An interrupted write never
// appears as an archive hit or a completed output directory.
fn write_node(dir: &Path, node: &Node) -> Result<()> {
    if dir.try_exists()? {
        return Err("output already exists".into());
    }
    publish(
        dir,
        &[
            ("final.proof", &node.proof),
            ("final.receipt.json", &encode_receipt_json(&node.receipt)?),
        ],
    )
}

fn publish(dir: &Path, files: &[(&str, &[u8])]) -> Result<()> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let temp = dir.with_file_name(format!(".part-{}-{timestamp}", std::process::id()));
    fs::create_dir(&temp)?;
    let result = (|| -> Result<()> {
        for (file, data) in files {
            let mut output = fs::File::create_new(temp.join(file))?;
            output.write_all(data)?;
            output.sync_all()?;
        }
        fs::rename(&temp, dir)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}

fn load_interval(engine: &impl Engine, dir: &Path) -> Result<Node> {
    let receipt = decode_receipt_json(&bounded(&dir.join("final.receipt.json"), 64 * 1024)?)?;
    let proof = bounded(&dir.join("final.proof"), 64 * 1024 * 1024)?;
    let start = Instant::now();
    engine.verify(&proof, receipt.seal(engine.program()))?;
    receipt.check_range()?;
    println!(
        "proof_check_ms={:.2}",
        start.elapsed().as_secs_f64() * 1000.
    );
    Ok(Node { receipt, proof })
}

fn load(engine: &impl Engine, dir: &Path) -> Result<Node> {
    let node = load_interval(engine, dir)?;
    if node.receipt.before != State::genesis(node.receipt.chain.genesis) {
        return Err("prefix does not start at genesis".into());
    }
    Ok(node)
}
fn report(receipt: &Receipt, program: Program, json_file: Option<&str>) -> Result<()> {
    let seal = receipt.seal(program);
    let statement = receipt.statement();
    let s = &receipt.after;
    println!(
        "verified=true height={} tip={} num_leaves={} live_utxos={} roots={} bip30_safe_until={} statement={} seal={}",
        s.height,
        hex::encode(s.tip),
        s.num_leaves,
        s.live_utxos,
        s.roots
            .iter()
            .map(|r| r.map_or_else(|| "empty".into(), hex::encode))
            .collect::<Vec<_>>()
            .join(","),
        receipt.bip30_safe_until,
        hex::encode(statement),
        hex::encode(seal)
    );
    if let Some(path) = json_file {
        let mut file = fs::File::create_new(path)?;
        let mut data = serde_json::to_value(receipt::ReceiptDoc::from(receipt))?;
        data["seal"] = hex::encode(seal).into();
        data["program_postcard"] = hex::encode(encode(&program)).into();
        serde_json::to_writer_pretty(&mut file, &data)?;
        file.write_all(b"\n")?;
    }
    Ok(())
}

fn verify(
    engine: &impl Engine,
    profile: Profile,
    dir: &Path,
    json_file: Option<&str>,
    negative: bool,
) -> Result<()> {
    let Node {
        mut receipt,
        mut proof,
    } = load(engine, dir)?;
    require_anchor(&receipt, profile)?;
    let program = engine.program();
    let seal = receipt.seal(program);
    report(&receipt, program, json_file)?;
    if negative {
        let other = if profile.target() == Profile::Mainnet.target() {
            Profile::Demo
        } else {
            Profile::Mainnet
        };
        if require_anchor(&receipt, other).is_ok() {
            return Err("accepted wrong checkpoint".into());
        }
        if let Some(root) = receipt.after.roots.first_mut() {
            *root = if root.is_some() { None } else { Some([0; 32]) };
        } else {
            receipt.after.roots.push(None);
        }
        if engine.verify(&proof, receipt.seal(program)).is_ok() {
            return Err("accepted substituted roots".into());
        }
        let mid = proof.len() / 2;
        proof[mid] ^= 1;
        if engine.verify(&proof, seal).is_ok() {
            return Err("accepted corrupt proof".into());
        }
        proof[mid] ^= 1;
        proof.push(0);
        if engine.verify(&proof, seal).is_ok() {
            return Err("accepted trailing data".into());
        }
        println!("rejected=checkpoint,roots,proof,trailing_bytes");
    }
    Ok(())
}
pub fn run<E: Engine>(setup: impl FnOnce(bool) -> Result<E>) -> Result<()> {
    run_with_args(&env::args().skip(1).collect::<Vec<_>>(), setup)
}
pub fn run_with_args<E: Engine>(
    args: &[String],
    setup: impl FnOnce(bool) -> Result<E>,
) -> Result<()> {
    let (json, args) = match args {
        [flag, path, cmd, ..]
            if flag == "--json"
                && matches!(cmd.as_str(), "verify" | "check" | "verify-archive") =>
        {
            (Some(path.as_str()), &args[2..])
        }
        _ => (None, args),
    };
    let (progress, archive, args) = match args {
        [cmd, inputs, dest] if cmd == "prove-leaf" => {
            return archive::prove_leaf(&mut setup(true)?, Path::new(inputs), Path::new(dest));
        }
        [flag, dir, cmd, inputs, first, count, start, file]
            if flag == "--archive" && cmd == "accept-leaf" =>
        {
            return archive::accept_leaf(
                &setup(false)?,
                Path::new(dir),
                Path::new(inputs),
                first.parse()?,
                count.parse()?,
                start.parse()?,
                Path::new(file),
            );
        }
        [flag, path, cmd, ..] if flag == "--progress" && cmd == "prove" => {
            (Some(Path::new(path)), None, &args[2..])
        }
        [flag, path, cmd, ..]
            if flag == "--archive"
                && matches!(
                    cmd.as_str(),
                    "prove" | "extend" | "prove-stream" | "extend-stream"
                ) =>
        {
            (None, Some(Path::new(path)), &args[2..])
        }
        [cmd, name, path] if cmd == "verify-archive" => {
            let profile = Profile::from_name(name)?;
            return archive::query(&mut setup(false)?, profile, Path::new(path), None, json);
        }
        [cmd, name, path, out] if cmd == "join-archive" => {
            let profile = Profile::from_name(name)?;
            let dest = Path::new(out);
            if dest.try_exists()? {
                return Err("output already exists".into());
            }
            return archive::query(
                &mut setup(true)?,
                profile,
                Path::new(path),
                Some(dest),
                None,
            );
        }
        _ => (None, None, args),
    };
    const USAGE: &str = "usage: [--progress DIR | --archive DIR] prove TARGET INPUT OUTPUT | \
        [--archive DIR] extend TARGET PREFIX INPUT OUTPUT | [--json FILE] verify|check TARGET OUTPUT | \
        [--json FILE] verify-archive TARGET DIR | join-archive TARGET DIR OUTPUT | \
        prove-leaf INPUT OUTPUT | --archive DIR accept-leaf INPUT FIRST COUNT START PROOF";
    let (cmd, name, input, prior, dest) = match args {
        [cmd, name, dir] if matches!(cmd.as_str(), "verify" | "check") => {
            (cmd, name, None, None, dir)
        }
        [cmd, name, input, out]
            if cmd == "prove" || (cmd == "prove-stream" && archive.is_some()) =>
        {
            (cmd, name, Some(input), None, out)
        }
        [cmd, name, prior, input, out]
            if cmd == "extend" || (cmd == "extend-stream" && archive.is_some()) =>
        {
            (cmd, name, Some(input), Some(prior), out)
        }
        _ => return Err(USAGE.into()),
    };
    let profile = Profile::from_name(name)?;
    let dir = Path::new(dest);
    if input.is_some() && dir.exists() {
        return Err("output already exists".into());
    }
    let start = Instant::now();
    let mut engine = setup(input.is_some())?;
    println!("setup_ms={:.2}", start.elapsed().as_secs_f64() * 1000.);
    if let Some(input) = input {
        let prior = prior.map(|p| load(&engine, Path::new(p))).transpose()?;
        let root = match (cmd.as_str(), archive) {
            ("prove-stream" | "extend-stream", Some(path)) => archive::reduce(
                &mut engine,
                profile,
                Path::new(input),
                path,
                prior,
                archive::Batches::Stream(&mut std::io::stdin().lock()),
            )?,
            _ => reduce(
                &mut engine,
                profile,
                Path::new(input),
                progress,
                archive,
                prior,
            )?,
        };
        write_node(dir, &root)?;
    }
    verify(&engine, profile, dir, json, cmd == "check")
}

#[cfg(test)]
mod tests;
