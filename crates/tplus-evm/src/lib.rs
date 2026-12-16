//! T+ EVM primitives: the `DepositVault` and `CredentialManager` contract bindings (see
//! [`deposit_vault`] and [`credential_manager`]) and the on-chain approval signing utilities
//! (see [`signing`]), and multi-endpoint RPC failover (see [`failover`]).
//!
//! Higher-level ergonomic deposit/withdraw/settle managers live in the
//! `tplus-client-managers` crate; the REST/WS client lives in `tplus-client`.
pub mod credential_manager;
pub mod deposit_forwarder_factory;
pub mod deposit_vault;
pub mod failover;
pub mod signing;

pub use credential_manager::{
    CredentialManager, CredentialManagerClient, CredentialManagerInstance,
};
pub use deposit_forwarder_factory::{DepositForwarderFactory, DepositForwarderFactoryInstance};
pub use deposit_vault::{DepositVault, DepositVaultInstance};
pub use signing::{ApprovalSigner, UnsignedSettlement, UnsignedWithdrawal, vault_domain_separator};
