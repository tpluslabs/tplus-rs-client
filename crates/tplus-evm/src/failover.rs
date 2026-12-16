//! RPC failover across several endpoints of one chain.
//!
//! Rotates across endpoints on transport/internal errors and tx-pricing send rejections.
//! Deterministic failures pass through unchanged, so revert/funds/nonce handling stays identical
//! to the single-RPC path.

use alloy::network::EthereumWallet;
use alloy::providers::{DynProvider, Provider, ProviderBuilder};
use alloy::transports::http::reqwest::Url;
use anyhow::{Context, Result, anyhow, bail};
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::warn;

const FAILOVER_RPC_CODES: &[&str] = &["-32603", "-32005", "-32004", "-32002", "-32001"];
/// Substrings marking a DETERMINISTIC error (identical on every endpoint):
/// never fail over.
const NON_FAILOVER_SUBSTR: &[&str] = &[
    "revert",
    "insufficient funds",
    "nonce",
    "already known",
    "intrinsic gas",
    "gas required exceeds",
];
/// Substrings marking a tx-pricing rejection; only fail over while broadcasting
/// a signed tx.
const TX_PRICING_SUBSTR: &[&str] = &["underpriced", "max fee per gas", "base fee", "fee too low"];
/// Substrings marking a TRANSIENT/upstream error worth another endpoint.
const FAILOVER_SUBSTR: &[&str] = &[
    "internal error",
    "timeout",
    "timed out",
    "temporarily",
    "try again",
    "rate limit",
    "too many requests",
    "capacity",
    "upstream",
    "bad gateway",
    "service unavailable",
    "gateway timeout",
    "502",
    "503",
    "504",
];

/// Rotates across the endpoint list, sticking to the endpoint that last
/// answered. NB(nondeterminism): the active endpoint is chosen at runtime by
/// upstream liveness.
pub struct FailoverRpc {
    hosts: Vec<String>,
    urls: Vec<String>,
    providers: Vec<DynProvider>,
    current: AtomicUsize,
}

impl FailoverRpc {
    pub fn new(urls: &[String], wallet: EthereumWallet) -> Result<Self> {
        let mut hosts = Vec::new();
        let mut parsed_urls = Vec::new();
        let mut providers = Vec::new();
        for url in urls {
            let parsed: Url = url
                .parse()
                .with_context(|| format!("bad RPC url {}", rpc_host(url)))?;
            hosts.push(rpc_host(url));
            parsed_urls.push(parsed.to_string());
            providers.push(
                ProviderBuilder::new()
                    .wallet(wallet.clone())
                    .connect_http(parsed)
                    .erased(),
            );
        }
        if providers.is_empty() {
            bail!("RPC url list is empty");
        }
        Ok(Self {
            hosts,
            urls: parsed_urls,
            providers,
            current: AtomicUsize::new(0),
        })
    }

    /// Endpoint hosts, safe to log.
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// `text` with every configured RPC url replaced by its host.
    fn redact_urls(&self, text: &str) -> String {
        self.urls
            .iter()
            .zip(&self.hosts)
            .fold(text.to_string(), |redacted, (url, host)| {
                redacted.replace(url.as_str(), host)
            })
    }

    /// Runs `operation` against the active endpoint, failing over to the next on a transient error.
    pub async fn run<T, F, Fut>(&self, method: &str, broadcasting: bool, operation: F) -> Result<T>
    where
        F: Fn(DynProvider) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let count = self.providers.len();
        let start = self.current.load(Ordering::Relaxed);
        let mut last = None;
        for hop in 0..count {
            let index = start.saturating_add(hop) % count;
            match operation(self.providers[index].clone()).await {
                Ok(value) => {
                    self.current.store(index, Ordering::Relaxed);
                    return Ok(value);
                }
                Err(error) => {
                    let message = self.redact_urls(&format!("{error:#}"));
                    let last_hop = hop == count.saturating_sub(1);
                    if last_hop || !should_failover(&message, broadcasting) {
                        return Err(anyhow!(message));
                    }
                    warn!(
                        host = self.hosts[index],
                        method,
                        error = message,
                        "rpc error, failing over to the next endpoint"
                    );
                    last = Some(anyhow!(message));
                }
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("no RPC endpoint answered {method}")))
    }
}

pub fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// Whether a provider error warrants trying another endpoint for this operation.
pub fn should_failover(error: &str, broadcasting: bool) -> bool {
    let error = error.to_lowercase();
    if contains_any(&error, NON_FAILOVER_SUBSTR) {
        return false;
    }
    if contains_any(&error, TX_PRICING_SUBSTR) {
        return broadcasting;
    }
    contains_any(&error, FAILOVER_RPC_CODES) || contains_any(&error, FAILOVER_SUBSTR)
}

/// Host only; never log the full url (it carries the provider api key).
fn rpc_host(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_failover_never_on_deterministic_errors() {
        assert!(!should_failover("execution reverted: Timelock", false));
        assert!(!should_failover("insufficient funds for gas", false));
        assert!(!should_failover("nonce too low", true));
    }

    #[test]
    fn test_should_failover_on_tx_pricing_only_while_broadcasting() {
        assert!(should_failover("transaction underpriced", true));
        assert!(!should_failover("transaction underpriced", false));
    }

    #[test]
    fn test_should_failover_on_transient_upstream_errors() {
        assert!(should_failover("error code -32603: internal error", false));
        assert!(should_failover("503 Service Unavailable", false));
        assert!(should_failover("rate limit exceeded", false));
        assert!(!should_failover("something specific to this call", false));
    }

    #[test]
    fn test_redact_urls_replaces_each_rpc_url_with_its_host() {
        let url = "https://arbitrum-sepolia.infura.io/v3/deadbeefsecret".to_string();
        let rpc = FailoverRpc::new(std::slice::from_ref(&url), EthereumWallet::default()).unwrap();

        assert_eq!(
            rpc.redact_urls(&format!("error sending request for url ({url})")),
            "error sending request for url (arbitrum-sepolia.infura.io)"
        );
    }

    #[test]
    fn test_rpc_host_hides_the_api_key() {
        assert_eq!(
            rpc_host("https://arbitrum-sepolia.infura.io/v3/deadbeefsecret"),
            "arbitrum-sepolia.infura.io"
        );
    }
}
