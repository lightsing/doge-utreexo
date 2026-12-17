//! Host sidecars only. The guest and statement still use postcard.
use crate::Result;
use doge_utreexo_core::{Chain, Hash, Receipt, State};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReceiptDoc {
    #[serde(deserialize_with = "object")]
    chain: ChainDoc,
    #[serde(deserialize_with = "object")]
    before: StateDoc,
    #[serde(deserialize_with = "object")]
    after: StateDoc,
    bip30_safe_until: u32,
    statement: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChainDoc {
    genesis: String,
    bip34_height: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateDoc {
    height: u32,
    block_hash: String,
    num_leaves: u64,
    live_utxos: u64,
    roots: Vec<Option<String>>,
}

// Serde also accepts structs as positional arrays. Only JSON objects carry field names.
fn object<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<T, D::Error> {
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            map: M,
        ) -> std::result::Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(std::marker::PhantomData))
}

fn hash(s: &str) -> Result<Hash> {
    if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("expected 64 lowercase hexadecimal characters".into());
    }
    let mut bytes = [0; 32];
    hex::decode_to_slice(s, &mut bytes)?;
    Ok(bytes)
}

impl From<&State> for StateDoc {
    fn from(s: &State) -> Self {
        Self {
            height: s.height,
            block_hash: hex::encode(s.tip),
            num_leaves: s.num_leaves,
            live_utxos: s.live_utxos,
            roots: s.roots.iter().map(|r| r.map(hex::encode)).collect(),
        }
    }
}

impl StateDoc {
    fn into_state(self) -> Result<State> {
        Ok(State {
            height: self.height,
            tip: hash(&self.block_hash)?,
            num_leaves: self.num_leaves,
            live_utxos: self.live_utxos,
            roots: self
                .roots
                .iter()
                .map(|r| r.as_deref().map(hash).transpose())
                .collect::<Result<_>>()?,
        })
    }
}

impl From<&Receipt> for ReceiptDoc {
    fn from(r: &Receipt) -> Self {
        Self {
            chain: ChainDoc {
                genesis: hex::encode(r.chain.genesis),
                bip34_height: r.chain.bip34_height,
            },
            before: (&r.before).into(),
            after: (&r.after).into(),
            bip30_safe_until: r.bip30_safe_until,
            statement: hex::encode(r.statement()),
        }
    }
}

pub fn encode_receipt_json(receipt: &Receipt) -> Result<Vec<u8>> {
    let mut json = serde_json::to_string_pretty(&ReceiptDoc::from(receipt))?;
    json.push('\n');
    Ok(json.into_bytes())
}

pub fn decode_receipt_json(bytes: &[u8]) -> Result<Receipt> {
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let doc: ReceiptDoc = object(&mut decoder)?;
    decoder.end()?;
    let receipt = Receipt {
        chain: Chain {
            genesis: hash(&doc.chain.genesis)?,
            bip34_height: doc.chain.bip34_height,
        },
        before: doc.before.into_state()?,
        after: doc.after.into_state()?,
        bip30_safe_until: doc.bip30_safe_until,
    };
    if receipt.statement() != hash(&doc.statement)? {
        return Err("receipt statement mismatch".into());
    }
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GENESIS, HEIGHT, MAINNET};
    use serde_json::{Value, json};

    fn sample_receipt() -> Receipt {
        Receipt {
            chain: MAINNET,
            before: State::genesis(GENESIS),
            after: State {
                height: 1,
                tip: GENESIS,
                num_leaves: 3,
                live_utxos: 1,
                roots: vec![None, Some([0xab; 32])],
            },
            bip30_safe_until: HEIGHT + 9,
        }
    }

    #[test]
    fn receipt_json_schema_and_round_trip() {
        let receipt = sample_receipt();
        let bytes = encode_receipt_json(&receipt).unwrap();
        assert!(bytes.starts_with(b"{\n  \"chain\""));
        assert!(bytes.ends_with(b"}\n"));
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            doc,
            json!({
                "chain": {"genesis": hex::encode(GENESIS), "bip34_height": HEIGHT},
                "before": {"height": 0, "block_hash": hex::encode(GENESIS), "num_leaves": 0, "live_utxos": 0, "roots": []},
                "after": {"height": 1, "block_hash": hex::encode(GENESIS), "num_leaves": 3, "live_utxos": 1, "roots": [null, "ab".repeat(32)]},
                "bip30_safe_until": HEIGHT + 9,
                "statement": hex::encode(receipt.statement())
            })
        );
        assert_eq!(decode_receipt_json(&bytes).unwrap(), receipt);
    }

    #[test]
    fn receipt_json_rejects_invalid_fields_and_stale_statements() {
        let receipt = sample_receipt();
        let bytes = encode_receipt_json(&receipt).unwrap();
        let original: Value = serde_json::from_slice(&bytes).unwrap();
        let decode = |doc: &Value| decode_receipt_json(&serde_json::to_vec(doc).unwrap());
        for path in [
            "/chain/genesis",
            "/before/block_hash",
            "/after/block_hash",
            "/after/roots/1",
            "/statement",
        ] {
            let mut doc = original.clone();
            let upper = doc
                .pointer(path)
                .unwrap()
                .as_str()
                .unwrap()
                .to_ascii_uppercase();
            for bad in [
                upper,
                "ab".repeat(31),
                "0x".to_owned() + &"ab".repeat(31),
                "gg".repeat(32),
            ] {
                *doc.pointer_mut(path).unwrap() = json!(bad);
                assert!(decode(&doc).is_err(), "{path}");
            }
        }
        for (path, key) in [
            ("", "statement"),
            ("/chain", "genesis"),
            ("/before", "roots"),
            ("/after", "height"),
        ] {
            let mut doc = original.clone();
            doc.pointer_mut(path).unwrap()["extra"] = json!(true);
            assert!(decode(&doc).is_err());
            let mut doc = original.clone();
            doc.pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(decode(&doc).is_err());
        }
        let mut doc = original.clone();
        doc["chain"] = json!([hex::encode(GENESIS), HEIGHT]);
        assert!(decode(&doc).is_err());
        let mut trailing = bytes;
        trailing.extend_from_slice(b"{}");
        assert!(decode_receipt_json(&trailing).is_err());
        for (path, value) in [
            ("/statement", json!("00".repeat(32))),
            ("/after/height", json!(2)),
        ] {
            let mut doc = original.clone();
            *doc.pointer_mut(path).unwrap() = value;
            assert_eq!(
                decode(&doc).unwrap_err().to_string(),
                "receipt statement mismatch"
            );
        }
    }
}
