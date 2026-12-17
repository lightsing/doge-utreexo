//! Native cross-check for a chronological Utreexo snapshot. Original append
//! ordinals are extra historical information that a sorted UTXO set omits.
use doge_utreexo_core::Hash;
use rustreexo::{
    node_hash::{AccumulatorHash, BitcoinNodeHash as Leaf},
    stump::Stump,
};

pub fn rebuild(count: u64, mut live: Vec<(u64, Hash)>) -> Result<Stump, &'static str> {
    live.sort_unstable_by_key(|&(position, _)| position);
    let mut active = live.into_iter().peekable();
    let mut roots = Vec::with_capacity(64);
    for index in 0..count {
        let mut node = match active.next_if(|&(pos, _)| pos == index) {
            Some((_, digest)) => Leaf::from(digest),
            None => Leaf::Empty,
        };
        for _ in 0..index.trailing_ones() {
            // Deletion promotes the surviving child. Never hash a padding value.
            node = match (roots.pop().ok_or("missing left peak")?, node) {
                (Leaf::Empty, other) | (other, Leaf::Empty) => other,
                (left, right) => Leaf::parent_hash(&left, &right),
            };
        }
        roots.push(node);
    }
    if active.next().is_some() {
        return Err("duplicate or out-of-range append ordinal");
    }
    Ok(Stump {
        leaves: count,
        roots,
    })
}

pub fn roots(stump: &Stump) -> String {
    stump
        .roots
        .iter()
        .map(|root| match root {
            Leaf::Empty => "empty".to_owned(),
            Leaf::Placeholder => unreachable!("a stump has no placeholders"),
            Leaf::Some(bytes) => hex::encode(bytes),
        })
        .collect::<Vec<_>>()
        .join(",")
}
