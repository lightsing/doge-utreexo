use super::*;
use protocol::*;

fn bytes(s: &str) -> Vec<u8> {
    hex::decode(s.trim()).unwrap()
}
fn one() -> Vec<u8> {
    bytes(include_str!("../fixtures/1.hex"))
}

#[test]
fn historical_bip34_mismatch_keeps_bip30_active() {
    let early = bytes(include_str!("../fixtures/1032483.hex"));
    let prev = bytes(include_str!("../fixtures/1034382.hex"));
    let block = bytes(include_str!("../fixtures/1034383.hex"));
    let child = bytes(include_str!("../fixtures/1034384.hex"));
    assert_eq!(display(double(&early)), CORE_BIP34);
    assert_eq!(display(double(&block)), ANCHOR);
    assert_eq!(&block[4..36], double(&prev));
    assert_eq!(&child[4..36], double(&block));
    assert_ne!(CORE_BIP34, ANCHOR);
}

#[test]
fn activation_coinbase_authenticated_by_merkle_root() {
    let raw = bytes(include_str!("../fixtures/coinbase.hex"));
    let cb = planchet_consensus::TxRef::decode_exact(&raw, DecodeLimits::default()).unwrap();
    let ids: Vec<_> = include_str!("../fixtures/txids.txt")
        .lines()
        .map(|s| display(bytes(s).try_into().unwrap()))
        .collect();
    assert_eq!(ids[0], double(&raw));
    assert_eq!(
        merkle(ids).unwrap(),
        bytes(include_str!("../fixtures/1034383.hex"))[36..68]
    );
    assert!(cb.is_coinbase());
    let script = cb.inputs().next().unwrap().script_sig();
    assert_eq!(script[0], 3);
    assert_eq!(
        u32::from_le_bytes([script[1], script[2], script[3], 0]),
        HEIGHT
    );
}

#[test]
fn same_root_duplicate_tail_is_rejected() {
    let (a, b, c) = ([1; 32], [2; 32], [3; 32]);
    assert!(merkle(vec![a, b, c]).is_ok());
    assert_eq!(merkle(vec![a, b, c, c]), Err("mutated merkle tree"));
}

fn block() -> BlockWitness {
    BlockWitness {
        raw: one(),
        spent: vec![],
        targets: vec![],
        siblings: vec![],
    }
}
#[test]
fn empty_or_changed_history_fails() {
    let mut state = State::genesis(GENESIS);
    assert!(
        execute(Witness {
            chain: Chain::MAINNET,
            before: state.clone(),
            blocks: vec![]
        })
        .is_err()
    );
    let mut b = block();
    b.raw[5] ^= 1;
    assert!(state.advance(Chain::MAINNET, &b).is_err());
    let mut b = block();
    *b.raw.last_mut().unwrap() ^= 1;
    assert!(state.advance(Chain::MAINNET, &b).is_err());
    let mut b = block();
    b.siblings.push([0; 32]);
    assert!(state.advance(Chain::MAINNET, &b).is_err());
    state.advance(Chain::MAINNET, &block()).unwrap();
    assert_eq!(state.tip, DEMO);
    assert_eq!((state.live_utxos, state.num_leaves), (1, 1));
}

#[test]
fn joins_require_continuity_and_both_program_bound_children() {
    let mut first = State::genesis(GENESIS);
    first.advance(Chain::MAINNET, &block()).unwrap();
    let mut second = first.clone();
    let raw = bytes(include_str!("../fixtures/2.hex"));
    second
        .advance(Chain::MAINNET, &BlockWitness { raw, ..block() })
        .unwrap();
    let left = Receipt {
        chain: Chain::MAINNET,
        before: State::genesis(GENESIS),
        after: first.clone(),
        bip30_safe_until: 1_386_474_927,
    };
    let right = Receipt {
        chain: Chain::MAINNET,
        before: first,
        after: second,
        bip30_safe_until: 1_386_474_933,
    };
    let p = Program::Sp1([42; 8]);
    let job = || Request {
        program: p,
        job: Job::Join(vec![left.clone(), right.clone()]),
    };
    let combined = Receipt::join(&[left.clone(), right.clone()]).unwrap();
    let mut checked = vec![];
    assert_eq!(
        job()
            .evaluate(|id, d| {
                checked.push((id, d));
                Ok(())
            })
            .unwrap(),
        combined.seal(p)
    );
    assert_eq!(checked, [(p, left.seal(p)), (p, right.seal(p))]);
    assert_ne!(
        combined.seal(Program::OpenVm {
            exe: [42; 32],
            vm: [42; 32],
        }),
        combined.seal(p)
    );
    assert!(
        job()
            .evaluate(|_, seal| if seal == left.seal(p) {
                Ok(())
            } else {
                Err("wrong child")
            })
            .is_err()
    );
    let mut wrong = right.clone();
    wrong.before.roots[0] = Some([17; 32]);
    assert!(Receipt::join(&[left.clone(), wrong]).is_err());
    assert!(combined.require_anchor(Profile::Pair).is_ok());
    assert!(combined.require_anchor(Profile::Spend).is_err());
    assert!(Receipt::join(&[right, left]).is_err());
}
