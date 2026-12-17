use doge_utreexo_core::{Chain, Hash, NO_BIP30_MATCH, Receipt, Result, State};
use hex_literal::hex;
use serde::{Deserialize, Serialize};

pub const HEIGHT: u32 = 1_034_383;
pub const ANCHOR: Hash = hex!("251f53c3e66f122347b7667c45aaadfffb52c2a05b8c80edcce68450b639f7f6");
pub const GENESIS: Hash = hex!("1a91e3dace36e2be3bf030a65679fe821aa1d6ef92e7c9902eb318182c355691");
pub const MAINNET: Chain = Chain {
    genesis: GENESIS,
    bip34_height: HEIGHT,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Demo,
    Pair,
    Nested,
    Spend,
    Mainnet,
    Custom(Chain, u32, Hash),
}

impl Profile {
    pub fn chain(self) -> Chain {
        match self {
            Self::Custom(chain, ..) => chain,
            _ => MAINNET,
        }
    }
    pub fn target(self) -> (u32, Hash) {
        match self {
            Self::Demo => (
                1,
                hex!("82bc68038f6034c0596b6e313729793a887fded6e92a31fbdf70863f89d9bea2"),
            ),
            Self::Pair => (
                2,
                hex!("ea5380659e02a68c073369e502125c634b2fb0aaf351b9360c673368c4f20c96"),
            ),
            Self::Nested => (
                4,
                hex!("df363f95151d8c38b1cf0ee8375d571c9a869d9e37489ba058982ace19bcdee4"),
            ),
            Self::Spend => (
                168,
                hex!("7b1768277085d9bfe7e7aacd40f7bc3ecdb03c45114579ef009990d22f332095"),
            ),
            Self::Mainnet => (HEIGHT, ANCHOR),
            Self::Custom(_, h, id) => (h, id),
        }
    }
    pub fn from_name(name: &str) -> Result<Self> {
        match name {
            "demo" => Ok(Self::Demo),
            "pair" => Ok(Self::Pair),
            "nested" => Ok(Self::Nested),
            "spend" => Ok(Self::Spend),
            "mainnet" => Ok(Self::Mainnet),
            _ => {
                let (chain, name) = if let Some((params, target)) = name.split_once('/') {
                    let (genesis, activation) = params
                        .split_once(':')
                        .ok_or("expected GENESIS:BIP34_HEIGHT")?;
                    let genesis = hex::decode(genesis)
                        .map_err(|_| "invalid genesis")?
                        .try_into()
                        .map_err(|_| "wrong genesis length")?;
                    let bip34_height = activation
                        .parse()
                        .map_err(|_| "invalid activation height")?;
                    if bip34_height >= NO_BIP30_MATCH {
                        return Err("invalid activation height");
                    }
                    (
                        Chain {
                            genesis,
                            bip34_height,
                        },
                        target,
                    )
                } else {
                    (MAINNET, name)
                };
                let (h, tip) = name
                    .split_once('@')
                    .ok_or("expected demo, pair, nested, spend, mainnet or HEIGHT@HASH")?;
                let height = h.parse().map_err(|_| "invalid height")?;
                if height == 0 {
                    return Err("empty range");
                }
                let hash = hex::decode(tip)
                    .map_err(|_| "invalid tip")?
                    .try_into()
                    .map_err(|_| "wrong tip length")?;
                Ok(Self::Custom(chain, height, hash))
            }
        }
    }
}

pub fn require_anchor(receipt: &Receipt, profile: Profile) -> Result<()> {
    receipt.check_range()?;
    if receipt.chain != profile.chain()
        || receipt.before != State::genesis(receipt.chain.genesis)
        || (receipt.after.height, receipt.after.tip) != profile.target()
    {
        return Err("wrong genesis or selected tip");
    }
    Ok(())
}
