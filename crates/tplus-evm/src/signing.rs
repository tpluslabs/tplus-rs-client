//! EVM approval signing, ported from `tplus-core`'s clearing-engine
//! (`ce-state-machine`'s `inventory::{settlement,withdrawals}::signature` and
//! the `domains` crate).
//!
//! `DepositVault.withdraw` and `executeAtomicSettlement` verify a plain
//! secp256k1 signature recovered to an administrator address over a keccak256
//! digest. [`ApprovalSigner`] wraps the operator (admin/CE) key and produces
//! those signatures from [`UnsignedSettlement`] / [`UnsignedWithdrawal`], so
//! callers never hand-roll the digest layout.

use alloy::primitives::{Address, B256, Bytes, U256, keccak256};
use alloy::signers::k256::ecdsa::{RecoveryId, Signature as K256Signature, SigningKey};
use alloy::signers::k256::elliptic_curve::rand_core::OsRng;
pub use chain_messages::vaults::{settlement_mode_from_id, settlement_mode_id};
use orderbook_messages::user_requests::SettlementMode;
use shared_messages::ChainAddress;

const SETTLEMENT_TYPEHASH_TEXT: &str = "SettlementApprovalV2";
const WITHDRAWAL_TYPEHASH_TEXT: &str = "WithdrawalApprovalV1";

/// Domain-separator schema version 1, pre-encoded to 32 bytes.
const SCHEMA_VERSION: [u8; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
];

/// Left-align an EVM address into a 32-byte word (`uint160(addr) << 96`), the
/// on-chain encoding for token/target fields.
fn addr_word(addr: Address) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[..20].copy_from_slice(addr.as_slice());
    w
}

/// The `DepositVault` domain separator for a vault, as computed by `domains::vault_domain_separator`.
pub fn vault_domain_separator(vault: Address, chain_id: u64) -> B256 {
    let ca = ChainAddress::from_evm(vault, chain_id);
    let chain = ca.chain();

    let mut bytes = Vec::with_capacity(32 * 4);
    bytes.extend_from_slice(&ca.address);
    let mut routing = [0u8; 32];
    routing[31] = chain.routing_id;
    bytes.extend_from_slice(&routing);
    let mut vm = [0u8; 32];
    vm[24..32].copy_from_slice(&chain.vm_id);
    bytes.extend_from_slice(&vm);
    bytes.extend_from_slice(&SCHEMA_VERSION);

    keccak256(bytes)
}

/// The data signed for an atomic settlement approval (`SettlementApprovalV2`).
/// Amounts are in on-chain (token) units; `token_in`/`token_out` are EVM
/// addresses; `user`/`settler` are 32-byte T+ public keys.
#[derive(Debug, Clone)]
pub struct UnsignedSettlement {
    pub vault: Address,
    pub chain_id: u64,
    pub user: B256,
    pub settler: B256,
    pub account_index: u64,
    pub token_in: Address,
    pub token_out: Address,
    pub amount_in: U256,
    pub amount_out: U256,
    pub mode: SettlementMode,
    pub nonce: u64,
    pub valid_until: U256,
}

impl UnsignedSettlement {
    /// The keccak256 digest the vault recovers the admin signature against.
    pub fn signing_hash(&self) -> B256 {
        let mut b = Vec::with_capacity(32 * 12);
        b.extend_from_slice(keccak256(SETTLEMENT_TYPEHASH_TEXT).as_slice());
        b.extend_from_slice(vault_domain_separator(self.vault, self.chain_id).as_slice());
        b.extend_from_slice(&addr_word(self.token_out));
        b.extend_from_slice(&self.amount_out.to_be_bytes::<32>());
        b.extend_from_slice(&addr_word(self.token_in));
        b.extend_from_slice(&self.amount_in.to_be_bytes::<32>());
        b.extend_from_slice(&U256::from(settlement_mode_id(self.mode)).to_be_bytes::<32>());
        b.extend_from_slice(self.user.as_slice());
        b.extend_from_slice(&U256::from(self.account_index).to_be_bytes::<32>());
        b.extend_from_slice(&U256::from(self.nonce).to_be_bytes::<32>());
        b.extend_from_slice(&self.valid_until.to_be_bytes::<32>());
        b.extend_from_slice(self.settler.as_slice());
        keccak256(b)
    }
}

/// The data signed for a withdrawal approval (`WithdrawalApprovalV1`).
#[derive(Debug, Clone)]
pub struct UnsignedWithdrawal {
    pub vault: Address,
    pub chain_id: u64,
    /// The withdrawing T+ user (the contract's `user`/signer field).
    pub user: B256,
    pub token: Address,
    pub amount: U256,
    pub nonce: u64,
    pub valid_until: U256,
    pub epoch_hash: B256,
    pub target: Address,
}

impl UnsignedWithdrawal {
    /// The keccak256 digest the vault recovers each admin signature against.
    pub fn signing_hash(&self) -> B256 {
        let mut b = Vec::with_capacity(32 * 9);
        b.extend_from_slice(keccak256(WITHDRAWAL_TYPEHASH_TEXT).as_slice());
        b.extend_from_slice(vault_domain_separator(self.vault, self.chain_id).as_slice());
        b.extend_from_slice(&addr_word(self.token));
        b.extend_from_slice(&self.amount.to_be_bytes::<32>());
        b.extend_from_slice(self.user.as_slice());
        b.extend_from_slice(&U256::from(self.nonce).to_be_bytes::<32>());
        b.extend_from_slice(&self.valid_until.to_be_bytes::<32>());
        b.extend_from_slice(self.epoch_hash.as_slice());
        b.extend_from_slice(&addr_word(self.target));
        keccak256(b)
    }
}

/// A secp256k1 operator key (vault administrator / CE signer) that produces
/// `DepositVault` approval signatures. Mirrors `encryption::sign_hash`.
#[derive(Clone)]
pub struct ApprovalSigner {
    key: SigningKey,
}

impl ApprovalSigner {
    /// Build from a 32-byte secp256k1 secret.
    pub fn from_secret(secret: &[u8; 32]) -> anyhow::Result<Self> {
        let key = SigningKey::from_bytes(secret.into())
            .map_err(|e| anyhow::anyhow!("invalid secp256k1 secret: {e}"))?;
        Ok(Self { key })
    }

    pub fn from_signing_key(key: SigningKey) -> Self {
        Self { key }
    }

    pub fn random() -> Self {
        Self {
            key: SigningKey::random(&mut OsRng),
        }
    }

    /// The administrator address the vault will recover for these signatures.
    pub fn address(&self) -> Address {
        Address::from_private_key(&self.key)
    }

    /// Sign a raw 32-byte digest as solady's `ECDSA.tryRecover` expects:
    /// 65 bytes `r || s || v` with `v` in {27, 28}.
    pub fn sign_hash(&self, hash: B256) -> Bytes {
        let (sig, recid): (K256Signature, RecoveryId) = self
            .key
            .sign_prehash_recoverable(hash.as_slice())
            .expect("prehash signing is infallible for a valid key");
        let mut out = Vec::with_capacity(65);
        out.extend_from_slice(&sig.r().to_bytes());
        out.extend_from_slice(&sig.s().to_bytes());
        out.push(recid.to_byte() + 27);
        Bytes::from(out)
    }

    /// Sign a settlement approval.
    pub fn sign_settlement(&self, approval: &UnsignedSettlement) -> Bytes {
        self.sign_hash(approval.signing_hash())
    }

    /// Sign a withdrawal approval.
    pub fn sign_withdrawal(&self, approval: &UnsignedWithdrawal) -> Bytes {
        self.sign_hash(approval.signing_hash())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::primitives::{Signature, address};

    fn sample_settlement(mode: SettlementMode) -> UnsignedSettlement {
        UnsignedSettlement {
            vault: address!("8800A71ad5201F7F3Cc519A20C6cDf8c29297EA3"),
            chain_id: 31337,
            user: B256::repeat_byte(0x01),
            settler: B256::repeat_byte(0x05),
            account_index: 0,
            token_in: address!("1111111111111111111111111111111111111111"),
            token_out: address!("2222222222222222222222222222222222222222"),
            amount_in: U256::from(3u64),
            amount_out: U256::from(2u64),
            mode,
            nonce: 0,
            valid_until: U256::from(4_000_000_000u64),
        }
    }

    #[test]
    fn test_settlement_mode_id_matches_contract_numbering() {
        assert_eq!(settlement_mode_id(SettlementMode::Spot), 0);
        assert_eq!(settlement_mode_id(SettlementMode::Margin), 1);
    }

    #[test]
    fn test_settlement_mode_from_id_round_trips() {
        for mode in [SettlementMode::Spot, SettlementMode::Margin] {
            let got = settlement_mode_from_id(settlement_mode_id(mode)).unwrap();
            assert_eq!(settlement_mode_id(got), settlement_mode_id(mode));
        }
        assert!(settlement_mode_from_id(2).is_err());
    }

    /// The mode word sits between `amount_in` and `user`, so a Spot and a Margin
    /// approval over otherwise identical terms must not share a digest.
    #[test]
    fn test_settlement_mode_changes_the_digest() {
        let spot = sample_settlement(SettlementMode::Spot);
        let margin = UnsignedSettlement {
            mode: SettlementMode::Margin,
            ..spot.clone()
        };
        assert_ne!(spot.signing_hash(), margin.signing_hash());
    }

    #[test]
    fn test_settlement_signing_hash_layout() {
        let s = sample_settlement(SettlementMode::Margin);
        let mut expected = Vec::new();
        expected.extend_from_slice(keccak256("SettlementApprovalV2").as_slice());
        expected.extend_from_slice(vault_domain_separator(s.vault, s.chain_id).as_slice());
        expected.extend_from_slice(&addr_word(s.token_out));
        expected.extend_from_slice(&s.amount_out.to_be_bytes::<32>());
        expected.extend_from_slice(&addr_word(s.token_in));
        expected.extend_from_slice(&s.amount_in.to_be_bytes::<32>());
        expected.extend_from_slice(&U256::from(1u8).to_be_bytes::<32>());
        expected.extend_from_slice(s.user.as_slice());
        expected.extend_from_slice(&U256::from(s.account_index).to_be_bytes::<32>());
        expected.extend_from_slice(&U256::from(s.nonce).to_be_bytes::<32>());
        expected.extend_from_slice(&s.valid_until.to_be_bytes::<32>());
        expected.extend_from_slice(s.settler.as_slice());
        assert_eq!(expected.len(), 32 * 12);
        assert_eq!(s.signing_hash(), keccak256(expected));
    }

    #[test]
    fn test_vault_domain_separator_matches_canonical_vector() {
        // Vector from `domains::tests::test_vault_domain_separator` in tplus-core.
        let vault = address!("8800A71ad5201F7F3Cc519A20C6cDf8c29297EA3");
        let expected = B256::from([
            47, 180, 19, 231, 193, 204, 22, 101, 191, 147, 15, 128, 171, 69, 71, 120, 101, 16, 94,
            103, 247, 79, 253, 177, 161, 236, 63, 108, 5, 191, 249, 162,
        ]);
        assert_eq!(vault_domain_separator(vault, 31337), expected);
    }

    #[test]
    fn test_settlement_signature_recovers_to_signer() {
        let signer = ApprovalSigner::random();
        let approval = sample_settlement(SettlementMode::Spot);
        let hash = approval.signing_hash();
        let sig = signer.sign_settlement(&approval);
        let recovered = Signature::try_from(sig.as_ref())
            .unwrap()
            .recover_address_from_prehash(&hash)
            .unwrap();
        assert_eq!(recovered, signer.address());
    }

    #[test]
    fn test_withdrawal_signature_recovers_to_signer() {
        let signer = ApprovalSigner::random();
        let approval = UnsignedWithdrawal {
            vault: address!("8800A71ad5201F7F3Cc519A20C6cDf8c29297EA3"),
            chain_id: 31337,
            user: B256::repeat_byte(0x01),
            token: address!("1111111111111111111111111111111111111111"),
            amount: U256::from(7u64),
            nonce: 0,
            valid_until: U256::from(4_000_000_000u64),
            epoch_hash: B256::repeat_byte(0x11),
            target: address!("3333333333333333333333333333333333333333"),
        };
        let hash = approval.signing_hash();
        let sig = signer.sign_withdrawal(&approval);
        let recovered = Signature::try_from(sig.as_ref())
            .unwrap()
            .recover_address_from_prehash(&hash)
            .unwrap();
        assert_eq!(recovered, signer.address());
    }

    #[test]
    fn test_from_secret_address_is_deterministic() {
        let secret = [7u8; 32];
        let a = ApprovalSigner::from_secret(&secret).unwrap();
        let b = ApprovalSigner::from_secret(&secret).unwrap();
        assert_eq!(a.address(), b.address());
    }
}
