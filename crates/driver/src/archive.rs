//! Immutable, height-addressed subtrees. Intervals are (before, after].
//! Physical batches may vary between runs. Only complete, aligned logical
//! leaves participate in binary carries. An incomplete tail can be extended.
use super::*;
use doge_utreexo_core::Chain;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Index {
    format: String,
    chain: Chain,
    program: Program,
    leaf_blocks: u32,
}

struct Archive<'a> {
    dir: &'a Path,
    width: u32,
}

impl<'a> Archive<'a> {
    fn open(dir: &'a Path, chain: Chain, program: Program, create: Option<u32>) -> Result<Self> {
        let path = dir.join("index.json");
        let expected = |leaf_blocks| Index {
            format: "doge-utreexo/tree/v1".into(),
            chain,
            program,
            leaf_blocks,
        };
        if let Some(width) = create {
            if !width.is_power_of_two() {
                return Err("invalid archive interval".into());
            }
            if !path.try_exists()? {
                if dir.try_exists()? && fs::read_dir(dir)?.next().is_some() {
                    return Err("missing index in nonempty archive".into());
                }
                let mut data = serde_json::to_vec_pretty(&expected(width))?;
                data.push(b'\n');
                publish(dir, &[("index.json", &data)])?;
            }
        }
        let index: Index = serde_json::from_slice(&bounded(&path, 4096)?)?;
        let width = index.leaf_blocks;
        if !width.is_power_of_two() || index != expected(create.unwrap_or(width)) {
            return Err("archive format, chain, program or interval mismatch".into());
        }
        Ok(Self { dir, width })
    }

    fn path(&self, from: u32, to: u32) -> PathBuf {
        self.dir.join(format!("{from:010}-{to:010}"))
    }

    // Use only authenticated entries. A different receipt at the same heights
    // (e.g. after a reorg) needs a separate archive, never an overwrite.
    fn cached(&self, engine: &impl Engine, expected: &Receipt) -> Result<Option<Node>> {
        let path = self.path(expected.before.height, expected.after.height);
        if !path.try_exists()? {
            return Ok(None);
        }
        let node = load_interval(engine, &path)?;
        if node.receipt != *expected {
            return Err(format!("conflicting archive entry {}", path.display()).into());
        }
        Ok(Some(node))
    }

    fn store(&self, engine: &impl Engine, node: &Node) -> Result<()> {
        let r = &node.receipt;
        let path = self.path(r.before.height, r.after.height);
        if let Err(err) = write_node(&path, node) {
            // A remote result and the local prover can finish the same leaf.
            // Never replace a winner or accept a different state transition.
            if self.cached(engine, r)?.is_some() {
                return Ok(());
            }
            return Err(err);
        }
        println!("archived={}", path.display());
        Ok(())
    }

    // Decompose a prefix from the largest complete subtree down to single
    // leaves and, only for an explicitly archived tip, a final partial leaf.
    fn cover(&self, engine: &impl Engine, height: u32) -> Result<Vec<Node>> {
        let mut nodes = Vec::new();
        let mut from = 0;
        while from < height {
            let remaining = height - from;
            let to = if remaining < self.width {
                height
            } else {
                from + (1 << remaining.ilog2())
            };
            let path = self.path(from, to);
            if !path.try_exists()? {
                return Err(format!("missing archived interval ({from}, {to}]").into());
            }
            let node = load_interval(engine, &path)?;
            if (node.receipt.before.height, node.receipt.after.height) != (from, to) {
                return Err("wrong archived interval".into());
            }
            nodes.push(node);
            from = to;
        }
        Ok(nodes)
    }

    fn push(&self, engine: &mut impl Engine, stack: &mut Vec<Node>, mut node: Node) -> Result<()> {
        let end = node.receipt.after.height;
        let mut width = self.width;
        while end.is_multiple_of(width) && (end / width).is_multiple_of(2) {
            let prev = stack.pop().ok_or("missing left subtree")?;
            let pair = vec![prev, node];
            let expected = combined(&pair)?;
            node = match self.cached(engine, &expected)? {
                Some(saved) => saved,
                None => {
                    let parent = join(engine, pair)?;
                    self.store(engine, &parent)?;
                    parent
                }
            };
            width *= 2;
        }
        stack.push(node);
        Ok(())
    }
}

fn combined(nodes: &[Node]) -> Result<Receipt> {
    if let [node] = nodes {
        return Ok(node.receipt.clone());
    }
    Ok(Receipt::join(
        &nodes.iter().map(|n| n.receipt.clone()).collect::<Vec<_>>(),
    )?)
}

fn finish(engine: &mut impl Engine, mut nodes: Vec<Node>) -> Result<Node> {
    if nodes.len() == 1 {
        return Ok(nodes.pop().unwrap());
    }
    join(engine, nodes)
}

pub(super) fn query(
    engine: &mut impl Engine,
    profile: Profile,
    dir: &Path,
    dest: Option<&Path>,
    json_file: Option<&str>,
) -> Result<()> {
    let archive = Archive::open(dir, profile.chain(), engine.program(), None)?;
    let nodes = archive.cover(engine, profile.target().0)?;
    let receipt = combined(&nodes)?;
    require_anchor(&receipt, profile)?;
    println!("intervals={}", nodes.len());
    if let Some(out) = dest {
        let root = finish(engine, nodes)?;
        write_node(out, &root)?;
    }
    report(&receipt, engine.program(), json_file)
}

// The producer sends the cumulative batch count only after publishing
// each complete logical leaf. EOF before the selected target is an error.
pub(super) enum Batches<'a> {
    Complete(u32),
    Stream(&'a mut dyn Read),
}

fn batch_receipt(receipts: &[Receipt]) -> Result<Receipt> {
    match receipts {
        [only] => Ok(only.clone()),
        _ => Ok(Receipt::join(receipts)?),
    }
}

fn prove_batches(
    engine: &mut impl Engine,
    inputs: &Path,
    first: u32,
    receipts: Vec<Receipt>,
    tail: Option<Node>,
    expected: &Receipt,
) -> Result<Node> {
    let mut batches = receipts.into_iter().skip(usize::from(tail.is_some()));
    let leaf = ordered_tree(
        engine,
        batches.len().try_into()?,
        vec![],
        tail,
        |engine, j| prove_input(engine, inputs, first + j, batches.next().unwrap()),
        join,
        |_, _| Ok(()),
    )?;
    if leaf.receipt != *expected {
        return Err("logical leaf receipt mismatch".into());
    }
    Ok(leaf)
}

// Independent jobs cover one complete aligned leaf. Its starting state need
// not be genesis. The coordinator supplies its own batch receipts on import.
fn leaf_inputs(inputs: &Path, first: u32, count: u32) -> Result<(Vec<Receipt>, Receipt)> {
    let width: u32 = fs::read_to_string(inputs.join("archive-every"))?
        .trim()
        .parse()?;
    if !width.is_power_of_two() || count == 0 || count > width {
        return Err("invalid leaf width or batch count".into());
    }
    let end = first.checked_add(count).ok_or("batch index overflow")?;
    let mut receipts = Vec::new();
    for i in first..end {
        let receipt = input_receipt(inputs, i)?;
        receipt.check_range()?;
        receipts.push(receipt);
    }
    let expected = batch_receipt(&receipts)?;
    if !expected.before.height.is_multiple_of(width)
        || expected.before.height.checked_add(width) != Some(expected.after.height)
    {
        return Err("expected one complete aligned leaf".into());
    }
    Ok((receipts, expected))
}

pub(super) fn prove_leaf(engine: &mut impl Engine, inputs: &Path, dest: &Path) -> Result<()> {
    if dest.try_exists()? {
        return Err("output already exists".into());
    }
    let count = fs::read_to_string(inputs.join("count"))?.trim().parse()?;
    let (receipts, expected) = leaf_inputs(inputs, 0, count)?;
    let leaf = prove_batches(engine, inputs, 0, receipts, None, &expected)?;
    write_node(dest, &leaf)
}

pub(super) fn accept_leaf(
    engine: &impl Engine,
    tree: &Path,
    inputs: &Path,
    first: u32,
    count: u32,
    start: u32,
    file: &Path,
) -> Result<()> {
    let (_, receipt) = leaf_inputs(inputs, first, count)?;
    let archive = Archive::open(tree, receipt.chain, engine.program(), None)?;
    if receipt.before.height != start
        || start.checked_add(archive.width) != Some(receipt.after.height)
    {
        return Err("unexpected worker interval".into());
    }
    let proof = bounded(file, 4 * 1024 * 1024)?;
    engine.verify(&proof, receipt.seal(engine.program()))?;
    archive.store(engine, &Node { receipt, proof })
}

pub(super) fn reduce(
    engine: &mut impl Engine,
    profile: Profile,
    inputs: &Path,
    dir: &Path,
    prefix: Option<Node>,
    mut batches: Batches<'_>,
) -> Result<Node> {
    let width = match fs::read_to_string(inputs.join("archive-every")) {
        Ok(n) => n.trim().parse()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 1024,
        Err(e) => return Err(e.into()),
    };
    let chain = profile.chain();
    let archive = Archive::open(dir, chain, engine.program(), Some(width))?;
    let mut state = State::genesis(chain.genesis);
    let mut stack = Vec::new();
    if let Some(prior) = prefix {
        state = prior.receipt.after.clone();
        stack = archive.cover(engine, state.height)?;
        if combined(&stack)? != prior.receipt {
            return Err("archive disagrees with extension prefix".into());
        }
    }
    let mut i = 0;
    while state.height < profile.target().0 {
        let count = match &mut batches {
            Batches::Complete(count) => *count,
            Batches::Stream(pipe) => {
                let mut bytes = [0; 4];
                pipe.read_exact(&mut bytes)
                    .map_err(|_| "producer stopped before target")?;
                u32::from_le_bytes(bytes)
            }
        };
        if count <= i {
            return Err("missing batches for archive leaf".into());
        }
        let end = profile
            .target()
            .0
            .min((state.height / width * width).saturating_add(width));
        // Complete the previous run's partial leaf, without mutating it.
        let tail = if !state.height.is_multiple_of(width) {
            Some(stack.pop().ok_or("missing previous tail")?)
        } else {
            None
        };
        let start = i;
        let mut receipts = Vec::new();
        if let Some(node) = &tail {
            receipts.push(node.receipt.clone());
        }
        while state.height < end {
            if i == count {
                return Err("incomplete archive leaf".into());
            }
            let r = input_receipt(inputs, i)?;
            r.check_range()?;
            if r.before != state || r.chain != chain {
                return Err("wrong input order".into());
            }
            if r.after.height > end {
                return Err(format!(
                    "chunk {i} crosses height {end}, prepare with --archive-every {width}"
                )
                .into());
            }
            state = r.after.clone();
            receipts.push(r);
            i += 1;
        }
        if matches!(batches, Batches::Stream(_)) && i != count {
            return Err("wrong streamed leaf boundary".into());
        }
        if end == profile.target().0
            && (i != count
                || state.tip != profile.target().1
                || fs::read_to_string(inputs.join("count"))?
                    .trim()
                    .parse::<u32>()?
                    != i)
        {
            return Err("wrong final batch count or tip".into());
        }
        let expected = batch_receipt(&receipts)?;
        let leaf = match archive.cached(engine, &expected)? {
            Some(saved) => saved,
            None => {
                let leaf = prove_batches(engine, inputs, start, receipts, tail, &expected)?;
                archive.store(engine, &leaf)?;
                leaf
            }
        };
        archive.push(engine, &mut stack, leaf)?;
    }
    if i == 0 {
        return Err("no new blocks to prove".into());
    }
    let root = finish(engine, stack)?;
    require_anchor(&root.receipt, profile)?;
    Ok(root)
}
