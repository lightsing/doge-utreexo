//! Native check using original append ordinals and the final live set.
#[path = "support/positions.rs"]
mod positions;
use doge_utreexo_core::*;
use doge_utreexo_driver::{Profile, encode_receipt_json, require_anchor};
use std::{
    collections::BTreeMap,
    env,
    fs::File,
    io::{BufReader, Read, Write},
};
type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn snapshot(mut archive: impl Read, profile: Profile) -> Res<Receipt> {
    let (height, tip) = profile.target();
    let chain = profile.chain();
    let mut bip30_safe_until = NO_BIP30_MATCH;
    let mut coins = BTreeMap::new();
    let (mut count, mut parent, mut size) = (0u64, chain.genesis, 0u64);
    for h in 0..=height {
        let mut header = [0; 8];
        archive.read_exact(&mut header)?;
        let len = u32::from_le_bytes(header[4..].try_into()?) as usize;
        if header[..4] != h.to_le_bytes() || !(81..=8_000_000).contains(&len) {
            return Err("invalid record".into());
        }
        let mut raw = vec![0; len];
        archive.read_exact(&mut raw)?;
        size += len as u64 + 8;
        if h == 0 {
            if display(double(&raw[..80])) != chain.genesis {
                return Err("wrong genesis".into());
            }
            continue;
        }
        let raw = doge_utreexo::strip_auxpow(raw)?;
        let delta = changes(&raw, h, parent, chain.bip34_height)?;
        bip30_safe_until = bip30_safe_until.min(delta.bip30_safe_until);
        for key in delta.spends {
            coins.remove(&key).ok_or("missing spend")?;
        }
        for (key, coin) in delta.creates {
            coins.insert(key, (count, *coin.leaf(key)));
            count += 1;
        }
        parent = delta.tip;
    }
    if parent != tip {
        return Err("wrong tip".into());
    }
    let live = coins.len() as u64;
    let stump = positions::rebuild(count, coins.into_values().collect())?;
    eprintln!(
        "archive_bytes={size} num_leaves={count} live_utxos={live} roots={}",
        positions::roots(&stump)
    );
    Ok(Receipt {
        chain,
        bip30_safe_until,
        before: State::genesis(chain.genesis),
        after: State::from_stump(chain, height, tip, live, stump)?,
    })
}
fn main() -> Res<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let (file, profile, out) = match args.as_slice() {
        [file, name] => (file, Profile::from_name(name)?, None),
        [file, name, flag, path] if flag == "--receipt" => {
            (file, Profile::from_name(name)?, Some(path))
        }
        _ => return Err("usage: snapshot ARCHIVE PROFILE [--receipt NEW_FILE]".into()),
    };
    let receipt = snapshot(BufReader::new(File::open(file)?), profile)?;
    require_anchor(&receipt, profile)?;
    if let Some(path) = out {
        File::create_new(path)?.write_all(&encode_receipt_json(&receipt)?)?;
    }
    println!("native_statement={}", hex::encode(receipt.statement()));
    Ok(())
}
