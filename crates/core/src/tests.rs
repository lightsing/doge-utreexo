use super::*;
fn bytes(s: &str) -> Vec<u8> {
    hex::decode(s.trim()).unwrap()
}
#[test]
fn activation_coinbase_authenticated_by_merkle_root() {
    let raw = bytes(include_str!("../../../fixtures/coinbase.hex"));
    let ids: Vec<_> = include_str!("../../../fixtures/txids.txt")
        .lines()
        .map(|s| display(bytes(s).try_into().unwrap()))
        .collect();
    assert_eq!(ids[0], double(&raw));
    assert_eq!(
        merkle(ids).unwrap(),
        bytes(include_str!("../../../fixtures/1034383.hex"))[36..68]
    );
}

#[test]
fn same_root_duplicate_tail_is_rejected() {
    let (a, b, c) = ([1; 32], [2; 32], [3; 32]);
    assert!(merkle(vec![a, b, c]).is_ok());
    assert_eq!(merkle(vec![a, b, c, c]), Err("mutated merkle tree"));
}
