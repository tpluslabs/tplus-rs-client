use std::env;

use anyhow::anyhow;

pub fn env(key: &str) -> anyhow::Result<String> {
    env::var(key).map_err(|_| anyhow!("missing env var {key}"))
}
