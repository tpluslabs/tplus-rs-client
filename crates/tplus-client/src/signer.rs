//! What signs an account's requests: its master key, or one of its registered additional
//! signers, an Ed25519 key ([`delegated_user`]) or an EVM wallet ([`EvmDelegatedUser`]).
//!
//! Mirrors `DelegatedUser` and `EvmDelegatedUser` in `tpluspy`. A delegated [`User`] names
//! the account it acts for in `inner` and holds the additional signer's key, never the account's master key: every
//! request it builds leaves the master `signature` empty and carries the signer's
//! co-signature in `additional_signers` instead, which the clearing engine weighs against the
//! account's multisig config (and the signer's maximum permission level).

use std::{fmt, sync::Arc};

use alloy_primitives::{Address, eip191_hash_message};
use ed25519_dalek::{Signer, SigningKey};
use k256::ecdsa::SigningKey as EvmSigningKey;
use oms_messages::auth::AuthToken;
use orderbook_messages::multisig::{AdditionalSigner, MultisigPermissionLevel, SignerKey};
use orderbook_messages::user::{User, UserPublicKey};
use orderbook_messages::user_requests::AddSingleSignerRequest;

/// A [`User`] that operates `account` through `signer`, an Ed25519 additional signer
/// registered on it (see [`crate::TplusWsClient::add_multisig_signer`]).
pub fn delegated_user(account: UserPublicKey, signer: SigningKey) -> User {
    User {
        inner: account,
        signing_key: signer,
    }
}

/// The signer an add-signer request names, as [`crate::TplusWsClient::add_multisig_signer`]
/// takes it: the request's fields other than the account and its nonces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddSignerTerms {
    pub signer: SignerKey,
    pub weight: u32,
    /// The signer's maximum signing window, from registration.
    pub session_duration_ns: u64,
    /// `None` leaves the field out of the signed request: the signer is uncapped.
    pub max_multisig_permission_level: Option<MultisigPermissionLevel>,
}

/// What [`crate::TplusWsClient::authenticate_with_signer`] returns.
#[derive(Debug, Clone)]
pub struct SignerLogin {
    pub token: AuthToken,
    /// The signed request the login sent.
    pub request: AddSingleSignerRequest,
}

/// Whether `user` acts for its account as an additional signer rather than the master key.
pub fn is_delegated(user: &User) -> bool {
    UserPublicKey::from(user.signing_key.verifying_key()) != user.inner
}

/// The `(signature, additional_signers)` pair a multisig-capable request carries for `payload`
/// signed by `user`: see [`AccountSigner::signing_parts`].
pub fn signing_parts(user: &User, payload: &[u8]) -> (Vec<u8>, Vec<AdditionalSigner>) {
    let signature = user.sign(payload);
    if !is_delegated(user) {
        return (signature, vec![]);
    }
    let additional = AdditionalSigner {
        signer: SignerKey::Ed25519(user.signing_key.verifying_key().to_bytes()),
        signature,
    };
    (vec![], vec![additional])
}

/// Context of every [`AccountSigner::signing_parts`] error: the request was not sent.
#[derive(Debug)]
pub(crate) struct SigningFailed;

impl fmt::Display for SigningFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("signing failed, the request was not sent")
    }
}

/// [`AccountSigner::signing_parts`] of `user`, its error marked [`SigningFailed`] once.
pub(crate) fn sign_payload(
    user: &dyn AccountSigner,
    payload: &[u8],
) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)> {
    user.signing_parts(payload).map_err(mark_signing_failed)
}

/// `error`, marked [`SigningFailed`] unless it already is.
pub(crate) fn mark_signing_failed(error: anyhow::Error) -> anyhow::Error {
    if error.is::<SigningFailed>() {
        error
    } else {
        error.context(SigningFailed)
    }
}

/// What signs an account's logins, orders and other requests: a [`User`] with an Ed25519 key,
/// or an [`EvmDelegatedUser`] with an EVM wallet. Implement it for a key held elsewhere.
pub trait AccountSigner: Send + Sync {
    /// The account the requests are made for.
    fn account(&self) -> UserPublicKey;

    /// The `(signature, additional_signers)` pair a multisig-capable request carries for
    /// `payload`: the master signature alone for an account's own key, or an empty master
    /// signature plus the additional signer's co-signature. An error reaches the caller, and
    /// the request is not sent. Called inline by async methods: it must not block for long,
    /// as the client's timeouts cannot interrupt it.
    fn signing_parts(&self, payload: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)>;

    /// A handle to this signer that a reconnecting stream keeps.
    fn to_shared(&self) -> Arc<dyn AccountSigner>;
}

impl AccountSigner for User {
    fn account(&self) -> UserPublicKey {
        self.inner
    }

    fn signing_parts(&self, payload: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)> {
        Ok(signing_parts(self, payload))
    }

    fn to_shared(&self) -> Arc<dyn AccountSigner> {
        Arc::new(self.clone())
    }
}

impl<T: AccountSigner + ?Sized> AccountSigner for &T {
    fn account(&self) -> UserPublicKey {
        (**self).account()
    }

    fn signing_parts(&self, payload: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)> {
        (**self).signing_parts(payload)
    }

    fn to_shared(&self) -> Arc<dyn AccountSigner> {
        (**self).to_shared()
    }
}

impl<T: AccountSigner + ?Sized> AccountSigner for Arc<T> {
    fn account(&self) -> UserPublicKey {
        (**self).account()
    }

    fn signing_parts(&self, payload: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)> {
        (**self).signing_parts(payload)
    }

    fn to_shared(&self) -> Arc<dyn AccountSigner> {
        (**self).to_shared()
    }
}

/// Operates an account through an EVM wallet registered on it as an additional signer, as the
/// wallets the T+ frontend adds are. Mirrors `EvmDelegatedUser` in `tpluspy`.
///
/// Every request carries the wallet's EIP-191 (`personal_sign`) signature. The wallet's key
/// signs blockchain transactions too: for an unattended trader, prefer an Ed25519 signer
/// capped at `Low` (see [`crate::TplusWsClient::add_multisig_signer`]).
#[derive(Clone)]
pub struct EvmDelegatedUser {
    account: UserPublicKey,
    wallet: EvmSigningKey,
}

impl EvmDelegatedUser {
    /// `wallet_key` is the wallet's 32-byte secp256k1 private key.
    pub fn new(account: UserPublicKey, wallet_key: &[u8; 32]) -> anyhow::Result<Self> {
        let wallet = EvmSigningKey::from_slice(wallet_key)
            .map_err(|_| anyhow::anyhow!("invalid EVM wallet private key"))?;
        Ok(Self { account, wallet })
    }

    /// The wallet as T+ registers it: pass it to
    /// [`crate::TplusWsClient::get_accounts_for_signer`] to find the accounts it signs for.
    pub fn signer_key(&self) -> SignerKey {
        let point = self.wallet.verifying_key().to_encoded_point(true);
        let mut key = [0u8; 33];
        key.copy_from_slice(point.as_bytes());
        SignerKey::Secp256k1(key)
    }

    /// The wallet's EVM address.
    pub fn address(&self) -> Address {
        Address::from_public_key(self.wallet.verifying_key())
    }
}

/// Names the account and the wallet's address, never its key.
impl fmt::Debug for EvmDelegatedUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EvmDelegatedUser")
            .field("account", &self.account)
            .field("address", &self.address())
            .finish_non_exhaustive()
    }
}

impl AccountSigner for EvmDelegatedUser {
    fn account(&self) -> UserPublicKey {
        self.account
    }

    fn signing_parts(&self, payload: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)> {
        let digest = eip191_hash_message(payload);
        let (signature, recovery_id) = self.wallet.sign_prehash_recoverable(digest.as_slice())?;
        // `r || s || v`, as wallets return it.
        let mut bytes = signature.to_vec();
        bytes.push(27 + recovery_id.to_byte());
        let additional = AdditionalSigner {
            signer: self.signer_key(),
            signature: bytes,
        };
        Ok((vec![], vec![additional]))
    }

    fn to_shared(&self) -> Arc<dyn AccountSigner> {
        Arc::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Verifier;

    #[test]
    fn master_user_signs_with_the_master_key() {
        let user = User::random();
        assert!(!is_delegated(&user));

        let (signature, additional_signers) = signing_parts(&user, b"payload");
        assert!(additional_signers.is_empty());
        user.inner.verify(b"payload", &signature).unwrap();
    }

    #[test]
    fn delegated_user_signs_with_the_additional_signer_only() {
        let account = User::random();
        let signer = User::random();
        let delegated = delegated_user(account.inner, signer.signing_key.clone());
        assert!(is_delegated(&delegated));
        assert_eq!(delegated.inner, account.inner);

        let (signature, additional_signers) = signing_parts(&delegated, b"payload");
        assert!(signature.is_empty(), "no master signature is produced");
        assert_eq!(additional_signers.len(), 1);
        assert_eq!(
            additional_signers[0].signer,
            SignerKey::Ed25519(signer.inner.0)
        );
        ed25519_dalek::VerifyingKey::from_bytes(&signer.inner.0)
            .unwrap()
            .verify(
                b"payload",
                &ed25519_dalek::Signature::from_slice(&additional_signers[0].signature).unwrap(),
            )
            .unwrap();
        // The co-signature is the signer's, not the account master's.
        assert!(
            account
                .inner
                .verify(b"payload", &additional_signers[0].signature)
                .is_err()
        );
    }

    /// Anvil's first development key.
    const WALLET_KEY: &str = "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";

    #[test]
    fn a_wallet_signs_as_eth_account_does() {
        let account = User::random().inner;
        let key: [u8; 32] = hex::decode(WALLET_KEY).unwrap().try_into().unwrap();
        let user = EvmDelegatedUser::new(account, &key).unwrap();
        assert_eq!(
            user.address().to_string(),
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
        );

        let (signature, additional_signers) = user.signing_parts(b"payload").unwrap();
        assert!(signature.is_empty(), "no master signature is produced");
        assert_eq!(additional_signers.len(), 1);
        let SignerKey::Secp256k1(public_key) = &additional_signers[0].signer else {
            panic!("not a wallet signer: {:?}", additional_signers[0].signer);
        };
        assert_eq!(
            hex::encode(public_key),
            "038318535b54105d4a7aae60c08fc45f9687181b4fdfc625bd1a753fa7397fed75"
        );
        // `Account.sign_message(encode_defunct(text="payload"))` of Python's eth_account.
        assert_eq!(
            hex::encode(&additional_signers[0].signature),
            "bea2b8adda304d8fbb5a41234c8ca9dc24871bc7e64d0b2707f398710735c12b\
             7924a297e650d034c93c8d187ceb89957e5f99e57120c58cc31128e1946f302d1b"
        );
    }

    #[test]
    fn a_wallet_key_is_never_printed_and_a_bad_one_is_refused() {
        let account = User::random().inner;
        let key: [u8; 32] = hex::decode(WALLET_KEY).unwrap().try_into().unwrap();
        let printed = format!("{:?}", EvmDelegatedUser::new(account, &key).unwrap());
        assert!(!printed.contains(&WALLET_KEY[..8]), "{printed}");
        assert!(EvmDelegatedUser::new(account, &[0; 32]).is_err());
    }
}
