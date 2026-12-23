//! Bounded, ordered prefetch of raw blocks from Dogecoin Core.
use super::{Profile, Res};
use base64::prelude::*;
use doge_utreexo_core::{Hash, State, display, double};
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, sync::mpsc, thread, time::Duration};

#[derive(Clone)]
struct Client {
    agent: ureq::Agent,
    url: ureq::http::Uri,
    auth: Option<ureq::http::HeaderValue>,
}

impl Client {
    fn connect() -> Res<Self> {
        let url: ureq::http::Uri = env::var("DOGE_RPC_URL")
            .map_err(|_| "set DOGE_RPC_URL")?
            .parse()
            .map_err(|_| "invalid DOGE_RPC_URL")?;
        let local = matches!(url.host(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if url.host().is_none()
            || url.authority().is_some_and(|a| a.as_str().contains('@'))
            || !(url.scheme_str() == Some("https") || local && url.scheme_str() == Some("http"))
        {
            return Err(
                "use HTTPS (HTTP only on loopback) and keep credentials out of DOGE_RPC_URL".into(),
            );
        }
        let auth = match (env::var("DOGE_RPC_USER"), env::var("DOGE_RPC_PASSWORD")) {
            (Ok(user), Ok(pass)) if !user.is_empty() && !user.contains(':') && !pass.is_empty() => {
                let encoded = BASE64_STANDARD.encode(format!("{user}:{pass}"));
                let mut value = ureq::http::HeaderValue::from_str(&format!("Basic {encoded}"))?;
                value.set_sensitive(true);
                Some(value)
            }
            (Err(env::VarError::NotPresent), Err(env::VarError::NotPresent)) => None,
            _ => return Err("set both DOGE_RPC_USER and DOGE_RPC_PASSWORD or neither".into()),
        };
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(45)))
            .build()
            .into();
        Ok(Self { agent, url, auth })
    }

    fn post(&self, body: &[u8]) -> std::result::Result<Vec<u8>, ureq::Error> {
        let mut req = self
            .agent
            .post(self.url.clone())
            .header("Content-Type", "application/json");
        if let Some(auth) = &self.auth {
            req = req.header("Authorization", auth.clone());
        }
        let mut response = req.send(body)?;
        if !response.status().is_success() {
            return Err(ureq::Error::StatusCode(response.status().as_u16()));
        }
        response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_vec()
    }

    // Dogecoin Core may return a batch in any order. Require exactly one
    // string per requested height and never log bodies or credentials.
    fn batch(&self, method: &str, params: Vec<(u32, Value)>) -> Res<Vec<String>> {
        let requests: Vec<_> = params
            .iter()
            .map(|(h, args)| json!({"id": h,"jsonrpc":"1.0","method":method,"params":args}))
            .collect();
        let body = serde_json::to_vec(&requests)?;
        let mut retries = 0;
        let bytes = loop {
            match self.post(&body) {
                Ok(bytes) => break bytes,
                Err(
                    ureq::Error::StatusCode(429 | 500..=599)
                    | ureq::Error::Timeout(_)
                    | ureq::Error::Io(_),
                ) if retries < 3 => {
                    eprintln!("RPC {method} height={} retry={}", params[0].0, retries + 1);
                    thread::sleep(Duration::from_secs(1 << retries));
                    retries += 1;
                }
                Err(ureq::Error::StatusCode(code)) => {
                    return Err(format!("RPC {method} HTTP {code}").into());
                }
                Err(_) => {
                    return Err(
                        format!("RPC {method} transport error or response over 64 MiB").into(),
                    );
                }
            }
        };
        let replies: Vec<Value> =
            serde_json::from_slice(&bytes).map_err(|_| "invalid RPC batch response")?;
        if replies.len() != params.len() {
            return Err("incomplete RPC batch".into());
        }
        let mut by_id = BTreeMap::new();
        for mut reply in replies {
            let id = reply["id"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("bad RPC id")?;
            if !reply["error"].is_null() {
                return Err(format!(
                    "RPC {method} failed at height {id}, code {:?}",
                    reply["error"]["code"].as_i64()
                )
                .into());
            }
            let Value::String(result) = reply["result"].take() else {
                return Err("bad RPC result".into());
            };
            if by_id.insert(id, result).is_some() {
                return Err("duplicate RPC id".into());
            }
        }
        params
            .into_iter()
            .map(|(id, _)| by_id.remove(&id).ok_or_else(|| "missing RPC id".into()))
            .collect()
    }

    fn hashes(&self, heights: impl Iterator<Item = u32>) -> Res<Vec<Hash>> {
        self.batch("getblockhash", heights.map(|h| (h, json!([h]))).collect())?
            .into_iter()
            .map(|s| {
                let mut hash = [0; 32];
                hex::decode_to_slice(s, &mut hash).map_err(|_| "bad RPC block hash")?;
                Ok(hash)
            })
            .collect()
    }

    fn fetch(&self, start: u32, end: u32) -> Res<Vec<Vec<u8>>> {
        let hashes = self.hashes(start..=end)?;
        let params = (start..=end)
            .zip(&hashes)
            .map(|(h, hash)| (h, json!([hex::encode(hash), 0])))
            .collect();
        self.batch("getblock", params)?
            .into_iter()
            .zip(hashes)
            .enumerate()
            .map(|(i, (s, hash))| {
                let h = start + i as u32;
                if !(162..=16_000_000).contains(&s.len()) {
                    return Err(format!("invalid block size at height {h}").into());
                }
                let raw = hex::decode(s).map_err(|_| format!("invalid block hex at height {h}"))?;
                if display(double(&raw[..80])) != hash {
                    return Err(format!("RPC block hash mismatch at height {h}").into());
                }
                Ok(raw)
            })
            .collect()
    }
}

type Group = std::result::Result<Vec<Vec<u8>>, String>;

pub(super) struct Blocks {
    workers: Vec<mpsc::Receiver<Group>>,
    pending: std::vec::IntoIter<Vec<u8>>,
    next: usize,
}

impl Blocks {
    pub fn new(profile: Profile, state: &State, batch: u32, parallel: u32) -> Res<Self> {
        if !(1..=128).contains(&batch) || !(1..=8).contains(&parallel) {
            return Err("expected --rpc-batch 1..128 and --rpc-workers 1..8".into());
        }
        let client = Client::connect()?;
        let (end, tip) = profile.target();
        if state.height >= end {
            return Err("checkpoint must precede target".into());
        }
        // A pruned RPC peer may have only the header at the checkpoint.
        let mut anchors = vec![0, end];
        let mut expected = vec![profile.chain().genesis, tip];
        if state.height > 0 {
            anchors.push(state.height);
            expected.push(state.tip);
        }
        if client.hashes(anchors.into_iter())? != expected {
            return Err("RPC does not match selected genesis, target or forest checkpoint".into());
        }
        let start = state.height + 1;
        // Round-robin lanes and rendezvous channels bound memory even when
        // the first group is slow. Closing the receivers stops prefetch.
        let mut workers = Vec::new();
        for lane in 0..parallel.min(((end - start) / batch).saturating_add(1)) {
            let (tx, rx) = mpsc::sync_channel(0);
            let client = client.clone();
            thread::spawn(move || {
                for first in (start + lane * batch..=end).step_by((parallel * batch) as usize) {
                    let last = end.min(first.saturating_add(batch - 1));
                    let result = client
                        .fetch(first, last)
                        .map_err(|e| format!("RPC {first}..={last}: {e}"));
                    let failed = result.is_err();
                    if tx.send(result).is_err() || failed {
                        break;
                    }
                }
            });
            workers.push(rx);
        }
        Ok(Self {
            workers,
            pending: Vec::new().into_iter(),
            next: 0,
        })
    }

    pub fn block(&mut self) -> Res<Vec<u8>> {
        if self.pending.len() == 0 {
            self.pending = self.workers[self.next]
                .recv()
                .map_err(|_| "RPC worker stopped")??
                .into_iter();
            self.next = (self.next + 1) % self.workers.len();
        }
        self.pending
            .next()
            .ok_or_else(|| "empty RPC response".into())
    }
}
