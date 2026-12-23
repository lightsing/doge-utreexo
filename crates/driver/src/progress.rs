//! Persist one newly completed subtree per input chunk. On a carry into
//! level k, the old prefix has no active subtree at k. Replacing only that
//! file keeps the previous prefix usable until the rename succeeds.
use super::*;
use std::io::Write;

const MAX_SLOT: u64 = 65 * 1024 * 1024;

fn slot(dir: &Path, level: u32) -> std::path::PathBuf {
    dir.join(format!("level-{level:02}.bin"))
}

pub(super) fn persist(dir: &Path, done: u32, node: &Node) -> Result<()> {
    let path = slot(dir, done.trailing_zeros());
    let temp = path.with_extension(format!("part-{}", std::process::id()));
    let bytes = encode(&(&node.receipt, node.proof.as_slice()));
    if bytes.len() as u64 + 4 > MAX_SLOT {
        return Err("oversize progress slot".into());
    }
    let mut file = fs::File::create_new(&temp)?;
    file.write_all(&done.to_le_bytes())?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)?;
    println!("saved_chunks={done}");
    Ok(())
}

pub(super) fn restore(
    dir: &Path,
    inputs: &Path,
    count: u32,
    profile: Profile,
    engine: &impl Engine,
) -> Result<Vec<Option<Node>>> {
    let expected = encode(&("utreexo/progress/v1", profile, engine.program(), count));
    let manifest = dir.join("manifest");
    if !dir.exists() {
        fs::create_dir(dir)?;
        fs::File::create_new(&manifest)?.write_all(&expected)?;
    }
    if bounded(&manifest, 1024)? != expected {
        return Err("wrong program, profile or chunk count in progress directory".into());
    }
    let mut done = 0u32;
    for level in 0..u32::BITS {
        let path = slot(dir, level);
        if path.try_exists()? {
            let mut buf = [0; 4];
            fs::File::open(path)?.read_exact(&mut buf)?;
            let n = u32::from_le_bytes(buf);
            if n.trailing_zeros() != level || n > count {
                return Err("invalid progress slot".into());
            }
            done = done.max(n);
        }
    }
    let levels = u32::BITS - done.leading_zeros();
    let mut pending = Vec::new();
    let mut state = State::genesis(profile.chain().genesis);
    let mut end = 0u32;
    // Descending occupied bits are exactly the adjacent prefix intervals.
    // Check identity, continuity and the input boundary of each interval.
    for level in (0..levels).rev() {
        let width = 1 << level;
        if done & width == 0 {
            pending.push(None);
            continue;
        }
        end += width;
        let bytes = bounded(&slot(dir, level), MAX_SLOT)?;
        if !bytes.starts_with(&end.to_le_bytes()) {
            return Err("missing or stale progress slot".into());
        }
        let (receipt, proof): (Receipt, Vec<u8>) = decode(&bytes[4..])?;
        let input = input_receipt(inputs, end - 1)?;
        if receipt.chain != profile.chain()
            || input.chain != receipt.chain
            || receipt.before != state
            || receipt.after != input.after
        {
            return Err("progress boundary disagrees with input".into());
        }
        engine.verify(&proof, receipt.seal(engine.program()))?;
        state = receipt.after.clone();
        pending.push(Some(Node { receipt, proof }));
    }
    pending.reverse();
    println!("restored_chunks={done}");
    Ok(pending)
}

#[cfg(test)]
mod tests {
    use super::*;

    // An inexpensive stand-in only for testing file recovery and scheduling.
    struct TestVerifier;
    impl Engine for TestVerifier {
        fn program(&self) -> Program {
            Program::Sp1([42; 8])
        }
        fn prove(&mut self, input: Vec<u8>, children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
            let request: Request = decode(&input)?;
            let mut proofs = children.into_iter();
            let seal = request.evaluate(|program, seal| {
                assert_eq!(program, self.program());
                assert_eq!(proofs.next().unwrap(), seal);
                Ok(())
            })?;
            assert!(proofs.next().is_none());
            Ok(seal.to_vec())
        }
        fn verify(&self, proof: &[u8], seal: Hash) -> Result<()> {
            if proof != seal {
                return Err("bad test seal".into());
            }
            Ok(())
        }
    }

    fn node(from: u32, to: u32) -> Node {
        let receipt = Receipt {
            chain: crate::MAINNET,
            bip30_safe_until: doge_utreexo_core::NO_BIP30_MATCH,
            before: State {
                height: from,
                ..State::genesis(crate::GENESIS)
            },
            after: State {
                height: to,
                ..State::genesis(crate::GENESIS)
            },
        };
        let proof = receipt.seal(TestVerifier.program()).to_vec();
        Node { receipt, proof }
    }

    #[test]
    fn final_json_receipt_is_verified_against_the_proof() -> Result<()> {
        let dir = env::temp_dir().join(format!("doge-final-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut receipt = node(0, 1).receipt;
        receipt.after.tip = Profile::Demo.target().1;
        let seal = receipt.seal(TestVerifier.program());
        let path = dir.join("final.receipt.json");
        fs::write(&path, encode_receipt_json(&receipt)?)?;
        fs::write(dir.join("final.proof"), seal)?;
        let report = dir.join("verified.json");
        verify(
            &TestVerifier,
            Profile::Demo,
            &dir,
            Some(report.to_str().unwrap()),
            false,
        )?;
        let mut verified: serde_json::Value = serde_json::from_slice(&fs::read(report)?)?;
        let fields = verified.as_object_mut().unwrap();
        assert_eq!(fields.remove("seal").unwrap(), hex::encode(seal));
        assert_eq!(
            fields.remove("program_postcard").unwrap(),
            hex::encode(encode(&TestVerifier.program()))
        );
        assert_eq!(
            verified,
            serde_json::from_slice::<serde_json::Value>(&fs::read(&path)?)?
        );
        receipt.bip30_safe_until -= 1;
        fs::write(path, encode_receipt_json(&receipt)?)?;
        assert!(load(&TestVerifier, &dir).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn extension_includes_prefix_in_final_join() -> Result<()> {
        let mut spans = Vec::new();
        let root = ordered_tree(
            &mut TestVerifier,
            7,
            Vec::new(),
            Some(node(0, 10)),
            |_, i| Ok(node(10 + i, 11 + i)),
            |engine, nodes| {
                spans.push(
                    nodes
                        .iter()
                        .map(|n| n.receipt.before.height)
                        .collect::<Vec<_>>(),
                );
                join(engine, nodes)
            },
            |_, _| Ok(()),
        )?;
        assert_eq!(spans.len(), 5);
        assert_eq!(spans.last().unwrap(), &[0, 10, 14, 16]);
        assert_eq!(root.receipt, node(0, 17).receipt);
        Ok(())
    }

    #[test]
    fn restores_each_prefix_and_rejects_stale_or_corrupt_data() -> Result<()> {
        let name = format!(
            "doge-progress-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let inputs = env::temp_dir().join(name);
        fs::create_dir(&inputs)?;
        let dir = inputs.join("progress");
        let count = 31u32;
        let load = || restore(&dir, &inputs, count, Profile::Mainnet, &TestVerifier);
        assert!(load()?.is_empty());
        // A partial write is never promoted to a completed slot.
        fs::write(dir.join("level-00.part-123"), b"incomplete")?;
        for done in 1..=count {
            let i = done - 1;
            fs::write(
                inputs.join(format!("{i:08}.receipt.json")),
                encode_receipt_json(&node(i, done).receipt)?,
            )?;
            let restored = load()?;
            let mut resumed_at = None;
            let out = ordered_tree(
                &mut TestVerifier,
                done,
                restored,
                None,
                |_, j| {
                    assert!(resumed_at.replace(j).is_none());
                    Ok(node(j, j + 1))
                },
                join,
                |n, item| persist(&dir, n, item),
            )?;
            assert_eq!(resumed_at, Some(i));
            assert_eq!(out.receipt, node(0, done).receipt);
        }
        let mut arities = Vec::new();
        let root = ordered_tree(
            &mut TestVerifier,
            count,
            load()?,
            None,
            |_, _| unreachable!(),
            |engine, nodes| {
                arities.push(nodes.len());
                join(engine, nodes)
            },
            |_, _| unreachable!(),
        )?;
        assert_eq!(arities, [5]);
        assert_eq!(root.receipt, node(0, count).receipt);
        assert!(restore(&dir, &inputs, count, Profile::Demo, &TestVerifier).is_err());
        assert!(restore(&dir, &inputs, count + 1, Profile::Mainnet, &TestVerifier).is_err());
        let path = slot(&dir, 0);
        let good = fs::read(&path)?;
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        fs::write(&path, bad)?;
        assert!(load().is_err());
        let mut foreign = node(30, 31);
        foreign.receipt.chain.bip34_height = 0;
        foreign.proof = foreign.receipt.seal(TestVerifier.program()).to_vec();
        persist(&dir, count, &foreign)?;
        assert!(load().is_err());
        fs::write(&path, good)?;
        fs::write(
            inputs.join("00000030.receipt.json"),
            encode_receipt_json(&node(30, 32).receipt)?,
        )?;
        assert!(load().is_err());
        fs::remove_file(slot(&dir, 3))?;
        assert!(load().is_err());
        fs::remove_dir_all(inputs)?;
        Ok(())
    }
}
