//! Signing for OMS user-requests (settlement, withdrawal, transfers, add-signer).
//!
//! The user's [`AccountSigner`] signs the inner struct as compact JSON.
//! Mirrors `matching::ValidateSignature::signing_payload` in tplus-core. An
//! additional signer (see [`crate::signer`]) leaves the master `signature` empty and its
//! co-signature rides in `additional_signers`.

use crate::signer::{AccountSigner, sign_payload};
use anyhow::Result;
use ed25519_dalek::Signer;
use orderbook_messages::multisig::AdditionalSigner;
use orderbook_messages::user::User;
use orderbook_messages::user_requests::{
    AddSingleSignerRequest, AddSingleSignerRequestPayload, CancelTransferRequest,
    ClearPositionRequest, ClearPositionRequestInner, InnerCancelTransferRequest,
    InnerResumeWithdrawalsRequest, InnerSettlementRequest, InnerTokenLiabilityRepaymentRequest,
    InnerTransferRequest, InnerUpdateMultisigConfigRequest, InnerWithdrawalRequest,
    ResumeWithdrawalsRequest, TokenLiabilityRepaymentRequest, TransferRequest, TxSettlementRequest,
    UpdateMultisigConfigRequest, WithdrawalRequest,
};
use serde::Serialize;
use shared_messages::Nonce;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static LAST_USER_ACTION_NONCE: AtomicU64 = AtomicU64::new(0);

/// Strictly-increasing per-process nonce for the user-action domains
/// (sub-account transfer, clear-position): at least the
/// millisecond clock, and above every nonce returned before in the process.
pub fn next_user_action_nonce() -> Nonce {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    loop {
        let last = LAST_USER_ACTION_NONCE.load(Ordering::Relaxed);
        let next = last.saturating_add(1).max(now_ms);
        if LAST_USER_ACTION_NONCE
            .compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return next;
        }
    }
}

/// `nonce`, or a generated one; [`next_user_action_nonce`] then stays above either.
pub(crate) fn resolve_user_action_nonce(nonce: Option<Nonce>) -> Nonce {
    match nonce {
        Some(nonce) => {
            LAST_USER_ACTION_NONCE.fetch_max(nonce, Ordering::Relaxed);
            nonce
        }
        None => next_user_action_nonce(),
    }
}

/// The exact bytes the clearing-engine verifies a request signature against:
/// the inner struct as JSON with all whitespace stripped. Mirrors
/// `ValidateSignature::signing_payload` (and `InnerSettlementRequest::to_bytes`).
pub fn signing_payload<T: Serialize>(inner: &T) -> Result<Vec<u8>> {
    let json = serde_json::to_string(inner)?;
    Ok(json.replace([' ', '\r', '\n'], "").into_bytes())
}

/// Sign a request inner with the user's ed25519 key, returning the raw signature.
pub fn sign_request<T: Serialize>(inner: &T, user: &User) -> Result<Vec<u8>> {
    Ok(user.sign(&signing_payload(inner)?))
}

/// The `(signature, additional_signers)` a request carries for `inner`:
/// see [`AccountSigner::signing_parts`].
fn request_signing_parts<T: Serialize>(
    inner: &T,
    user: &dyn AccountSigner,
) -> Result<(Vec<u8>, Vec<AdditionalSigner>)> {
    sign_payload(user, &signing_payload(inner)?)
}

/// Build a signed `TxSettlementRequest` for `POST /settlement/init`.
pub fn sign_settlement_request(
    inner: InnerSettlementRequest,
    nonce: Option<Nonce>,
    user: &dyn AccountSigner,
) -> Result<TxSettlementRequest> {
    // Not `signing_payload`: the CE's preimage omits an unset `vault` where this struct emits null.
    let (signature, additional_signers) = sign_payload(user, &inner.to_bytes()?)?;
    Ok(TxSettlementRequest {
        inner,
        signature,
        nonce,
        additional_signers,
    })
}

/// Build a signed `WithdrawalRequest` for `POST /withdrawal/init`.
pub fn sign_withdrawal_request(
    inner: InnerWithdrawalRequest,
    user: &dyn AccountSigner,
) -> Result<WithdrawalRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(WithdrawalRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Build a signed `CancelTransferRequest` for `POST /account/transfer/cancel`.
pub fn sign_cancel_transfer_request(
    inner: InnerCancelTransferRequest,
    user: &dyn AccountSigner,
) -> Result<CancelTransferRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(CancelTransferRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Build a signed `ResumeWithdrawalsRequest` for `POST /withdrawal/resume`.
/// `inner.user` must be the signer; `inner.target_user` may be any user.
/// `inner.nonce` is a user-action nonce (see [`next_user_action_nonce`]).
pub fn sign_resume_withdrawals_request(
    inner: InnerResumeWithdrawalsRequest,
    user: &dyn AccountSigner,
) -> Result<ResumeWithdrawalsRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(ResumeWithdrawalsRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Build a signed `TransferRequest` for `POST /account/transfer/sub-account`.
pub fn sign_transfer_request(
    inner: InnerTransferRequest,
    user: &dyn AccountSigner,
) -> Result<TransferRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(TransferRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Sign a token liability repayment, preserving the independent CE nonce domain.
pub fn sign_token_liability_repayment_request(
    inner: InnerTokenLiabilityRepaymentRequest,
    user: &dyn AccountSigner,
) -> Result<TokenLiabilityRepaymentRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(TokenLiabilityRepaymentRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Build a signed `ClearPositionRequest` for
/// `POST /account/transfer/clear-position`.
pub fn sign_clear_position_request(
    inner: ClearPositionRequestInner,
    user: &dyn AccountSigner,
) -> Result<ClearPositionRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(ClearPositionRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Build a signed `AddSingleSignerRequest` for `POST /multisig/add-signer`.
pub fn sign_add_single_signer_request(
    inner: AddSingleSignerRequestPayload,
    user: &dyn AccountSigner,
) -> Result<AddSingleSignerRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(AddSingleSignerRequest {
        inner,
        signature,
        additional_signers,
    })
}

/// Build a signed `UpdateMultisigConfigRequest` for `POST /multisig/config`.
/// `inner.nonce` is the `ce_nonce` of `GET /nonce/{user_id}`.
pub fn sign_update_multisig_config_request(
    inner: InnerUpdateMultisigConfigRequest,
    user: &dyn AccountSigner,
) -> Result<UpdateMultisigConfigRequest> {
    let (signature, additional_signers) = request_signing_parts(&inner, user)?;
    Ok(UpdateMultisigConfigRequest {
        inner,
        signature,
        additional_signers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::U256;
    use ed25519_dalek::Verifier;
    use orderbook_messages::account_index::{AccountIndex, TradingAccountIndex};
    use orderbook_messages::accounting_operation::{TokenAccount, TokenLiabilityRepayment};
    use orderbook_messages::user::UserPublicKey;
    use orderbook_messages::user_requests::SettlementMode;
    use orderbook_messages::{AssetAddress, AssetIdentifier, TradingAccountKind};
    use shared_messages::{ChainId, ToBytes32};

    fn sample_transfer(user: &User) -> InnerTransferRequest {
        InnerTransferRequest {
            user: user.inner,
            source_index: AccountIndex::MARGIN,
            target_index: AccountIndex::new(4),
            transfer_asset: AssetIdentifier::Index(9),
            transfer_amount: U256::from(500u64),
            target_account_type: Some(TradingAccountKind::Isolated { asset: 9 }),
            nonce: 3,
        }
    }

    #[test]
    fn test_margin_transfer_payload_is_pinned() {
        let mut inner = sample_transfer(&User::random());
        inner.user = UserPublicKey([0; 32]);
        let payload = String::from_utf8(signing_payload(&inner).unwrap()).unwrap();
        let expected = format!(
            r#"{{"user":"{}","source_index":1,"target_index":4,"transfer_asset":"9","transfer_amount":"500","target_account_type":{{"Isolated":{{"asset":9}}}},"nonce":3}}"#,
            "0".repeat(64)
        );
        assert_eq!(payload, expected);
    }

    #[test]
    fn test_token_funding_to_trading_transfer_signs_and_round_trips() {
        let user = User::random();
        let inner = InnerTransferRequest {
            user: user.inner,
            source_index: AccountIndex::MAIN,
            target_index: AccountIndex::MARGIN,
            transfer_asset: AssetIdentifier::Address(AssetAddress::new([1u8; 32], ChainId::evm(1))),
            transfer_amount: U256::from(100u64),
            target_account_type: None,
            nonce: 1,
        };
        let payload = signing_payload(&inner).unwrap();
        let back: InnerTransferRequest = serde_json::from_slice(&payload).unwrap();
        assert_eq!(back, inner);
        let req = sign_transfer_request(inner, &user).unwrap();
        user.inner.verify(&payload, &req.signature).unwrap();
    }

    #[test]
    fn test_payload_is_compact() {
        let user = User::random();
        let payload = signing_payload(&sample_transfer(&user)).unwrap();
        assert!(!payload.contains(&b' '));
        assert!(!payload.contains(&b'\n'));
    }

    #[test]
    fn test_transfer_signature_verifies() {
        let user = User::random();
        let inner = sample_transfer(&user);
        let req = sign_transfer_request(inner.clone(), &user).unwrap();
        let payload = signing_payload(&inner).unwrap();
        user.inner.verify(&payload, &req.signature).unwrap();
    }

    #[test]
    fn test_empty_signature_is_rejected() {
        let user = User::random();
        let inner = sample_transfer(&user);
        let payload = signing_payload(&inner).unwrap();
        assert!(user.inner.verify(&payload, &vec![]).is_err());
    }

    #[test]
    fn test_settlement_request_signature_verifies() {
        let user = User::random();
        let asset = address_word();
        let inner = InnerSettlementRequest::new(
            user.inner,
            TradingAccountIndex::DEFAULT,
            Some(user.inner),
            SettlementMode::Spot,
            asset,
            U256::from(100u64),
            asset,
            U256::from(200u64),
            ChainId::evm(42161),
            0,
            None,
        );
        let req = sign_settlement_request(inner.clone(), None, &user).unwrap();
        // The CE's own preimage, not ours: `to_bytes` omits an unset `vault`.
        user.inner
            .verify(&inner.to_bytes().unwrap(), &req.signature)
            .unwrap();
        assert!(
            !inner
                .to_bytes()
                .unwrap()
                .windows(7)
                .any(|w| w == b"\"vault\"")
        );
    }

    /// The fee bound is part of what a settlement request signs: the signature over the
    /// bounded request does not verify against the unbounded preimage or a changed bound,
    /// nor the unbounded signature against a bound added afterwards.
    #[test]
    fn test_settlement_request_signs_its_fee_bound() {
        let user = User::random();
        let asset = address_word();
        let unbounded = InnerSettlementRequest::new(
            user.inner,
            TradingAccountIndex::DEFAULT,
            Some(user.inner),
            SettlementMode::Spot,
            asset,
            U256::from(100u64),
            asset,
            U256::from(200u64),
            ChainId::evm(42161),
            0,
            None,
        );
        let bounded = unbounded.clone().with_max_fee(Some(U256::from(25u64)));
        let req = sign_settlement_request(bounded.clone(), None, &user).unwrap();
        user.inner
            .verify(&bounded.to_bytes().unwrap(), &req.signature)
            .unwrap();
        assert!(
            user.inner
                .verify(&unbounded.to_bytes().unwrap(), &req.signature)
                .is_err()
        );
        let changed = unbounded.clone().with_max_fee(Some(U256::from(26u64)));
        assert!(
            user.inner
                .verify(&changed.to_bytes().unwrap(), &req.signature)
                .is_err()
        );
        let unbounded_req = sign_settlement_request(unbounded.clone(), None, &user).unwrap();
        assert!(
            user.inner
                .verify(&bounded.to_bytes().unwrap(), &unbounded_req.signature)
                .is_err()
        );
    }

    /// Same for a withdrawal request: the bound, `null` included, is in the signed payload,
    /// so a bound changed, removed or added after signing no longer verifies.
    #[test]
    fn test_withdrawal_request_signs_its_fee_bound() {
        let user = User::random();
        let unbounded = InnerWithdrawalRequest {
            tplus_user: user.inner,
            asset: AssetAddress::new([1u8; 32], ChainId::evm(42161)),
            amount: U256::from(100u64),
            nonce: None,
            target: [0u8; 32],
            max_fee: None,
        };
        let bounded = InnerWithdrawalRequest {
            max_fee: Some(U256::from(25u64)),
            ..unbounded.clone()
        };
        let req = sign_withdrawal_request(bounded.clone(), &user).unwrap();
        user.inner
            .verify(&signing_payload(&bounded).unwrap(), &req.signature)
            .unwrap();
        assert!(
            user.inner
                .verify(&signing_payload(&unbounded).unwrap(), &req.signature)
                .is_err()
        );
        let changed = InnerWithdrawalRequest {
            max_fee: Some(U256::from(26u64)),
            ..unbounded.clone()
        };
        assert!(
            user.inner
                .verify(&signing_payload(&changed).unwrap(), &req.signature)
                .is_err()
        );
        let unbounded_req = sign_withdrawal_request(unbounded.clone(), &user).unwrap();
        assert!(
            user.inner
                .verify(
                    &signing_payload(&bounded).unwrap(),
                    &unbounded_req.signature
                )
                .is_err()
        );
        assert!(
            String::from_utf8(signing_payload(&unbounded).unwrap())
                .unwrap()
                .ends_with(r#""max_fee":null}"#)
        );
    }

    #[test]
    fn test_next_user_action_nonce_strictly_increases() {
        let a = next_user_action_nonce();
        let b = next_user_action_nonce();
        let c = next_user_action_nonce();
        assert!(a < b && b < c);
    }

    #[test]
    fn test_clear_position_preimage_is_stable() {
        let user = User::random();
        let inner = ClearPositionRequestInner {
            user: user.inner,
            account: TradingAccountIndex::DEFAULT,
            asset: 200,
            nonce: 7,
        };
        let payload = String::from_utf8(signing_payload(&inner).unwrap()).unwrap();
        assert!(payload.contains("\"account\":1"), "{payload}");
        assert!(payload.contains("\"asset\":200"), "{payload}");
        let req = sign_clear_position_request(inner.clone(), &user).unwrap();
        user.inner
            .verify(&signing_payload(&inner).unwrap(), &req.signature)
            .unwrap();
    }

    fn address_word() -> [u8; 32] {
        alloy_primitives::address!("62622E77D1349Face943C6e7D5c01C61465FE1dc").to_bytes32(true)
    }
    #[test]
    fn transfer_signed_preimage_matches_messages_fixture() {
        let inner = InnerTransferRequest {
            user: orderbook_messages::user::UserPublicKey([7; 32]),
            source_index: orderbook_messages::account_index::AccountIndex::MAIN,
            target_index: orderbook_messages::account_index::AccountIndex::new(2),
            transfer_asset: orderbook_messages::AssetIdentifier::Index(3),
            transfer_amount: alloy_primitives::U256::from(100_000_000_000_000_000_000u128),
            target_account_type: Some(orderbook_messages::TradingAccountKind::CrossMargin),
            nonce: 9,
        };
        assert_eq!(
            String::from_utf8(signing_payload(&inner).unwrap()).unwrap(),
            r#"{"user":"0707070707070707070707070707070707070707070707070707070707070707","source_index":0,"target_index":2,"transfer_asset":"3","transfer_amount":"100000000000000000000","target_account_type":"CrossMargin","nonce":9}"#
        );
    }
    #[test]
    fn token_liability_repayment_signature_covers_source_token_amount_and_nonce() {
        let user = User::random();
        let inner = InnerTokenLiabilityRepaymentRequest {
            user: user.inner,
            repayment: TokenLiabilityRepayment {
                source: TokenAccount::Funding,
                asset: orderbook_messages::AssetAddress::new([7; 32], ChainId::evm(1)),
                amount: shared_messages::RepresentationAmount::new(U256::from(12)),
            },
            nonce: 42,
        };
        let request = sign_token_liability_repayment_request(inner, &user).unwrap();
        let encoded = serde_json::to_vec(&request).unwrap();
        let decoded: TokenLiabilityRepaymentRequest = serde_json::from_slice(&encoded).unwrap();
        let payload = signing_payload(&decoded.inner).unwrap();
        user.inner.verify(&payload, &decoded.signature).unwrap();
        let mut changed = decoded.inner;
        changed.nonce = 43;
        assert!(
            user.inner
                .verify(&signing_payload(&changed).unwrap(), &decoded.signature)
                .is_err()
        );
    }
}
