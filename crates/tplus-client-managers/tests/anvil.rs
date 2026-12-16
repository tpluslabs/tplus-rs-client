//! EVM end-to-end tests for the managers, run against the real `DepositVault`
//! contract on a local `anvil` node.
//!
//! These are `#[ignore]`d so a plain `cargo test` (no Foundry installed) stays
//! green. Run them with Foundry on `PATH`:
//!
//! ```sh
//! cargo test --features test-helpers -- --ignored
//! ```
//!
//! The vault is deployed from the `deposit_vault` binding (artifact bytecode);
//! the mock token / executor bytecode is embedded from
//! `tests/artifacts/*.bin`.

use alloy::contract::{CallBuilder, CallDecoder};
use alloy::network::{EthereumWallet, TransactionBuilder};
use alloy::node_bindings::{Anvil, AnvilInstance};
use alloy::primitives::{Address, B256, Bytes, U256, keccak256};
use alloy::providers::{Provider, ProviderBuilder};
use alloy::rpc::types::{TransactionReceipt, TransactionRequest};
use alloy::signers::local::PrivateKeySigner;
use alloy::sol;
use alloy::sol_types::{SolCall, SolValue};
use chain_messages::api::deposit::DepositAddress;
use orderbook_messages::user_requests::SettlementMode;
use tplus_client_managers::{
    DepositAddressError, DepositArgs, DepositManager, ExecuteWithdrawalArgs, SettlementManager,
    WithdrawalApproval, WithdrawalInfo, WithdrawalManager,
};
use tplus_evm::credential_manager::{ERC1967ProxyFactory, ProxyDeployed};
use tplus_evm::deposit_forwarder_factory::DepositForwarderFactory;
use tplus_evm::deposit_vault::{DepositVault, GovernanceSnapshot};
use tplus_evm::signing::{
    ApprovalSigner, UnsignedSettlement, UnsignedWithdrawal, settlement_mode_id,
    vault_domain_separator,
};
use url::Url;

const CHAIN_ID: u64 = 31337;
/// The governance universe the vault and its forwarder factory share.
const UNIVERSE_ID: B256 = B256::repeat_byte(0x07);
const DEPOSIT_ADDRESS_INDEX: u32 = 3;

// Deterministic anvil dev keys (default "test test ... junk" mnemonic).
const KEY_OWNER: &str = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
const KEY_DEPOSITOR: &str = "0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";
const KEY_ADMIN: &str = "0x5de4111afa1a4b94908f83103eb1f1706367c2e68ca870fc3fb9a804cdab365a";
const KEY_EXECUTOR: &str = "0x7c852118294e51e653712a81e05800f419141751be58f605c371e15141b007a6";

sol! {
    #[sol(rpc)]
    contract Erc20 {
        function mint(address to, uint256 value) external;
        function approve(address spender, uint256 amount) external returns (bool);
        function balanceOf(address account) external view returns (uint256);
    }

    #[sol(rpc)]
    contract Executor {
        struct Settlement {
            address tokenOut;
            uint256 amountOut;
            address tokenIn;
            uint256 amountIn;
            uint8 mode;
            bytes32 user;
            uint64 account;
            uint64 nonce;
            uint256 validUntil;
        }
        function run(
            address vault,
            Settlement order,
            bytes32 settler,
            bytes data,
            bytes signature
        ) external;
    }
}

fn parse_hex(s: &str) -> Bytes {
    let s = s.trim();
    let s = s.strip_prefix("0x").unwrap_or(s);
    Bytes::from(hex::decode(s).expect("valid hex bytecode"))
}

fn erc20_code() -> Bytes {
    parse_hex(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/artifacts/MockERC20.bin"
    )))
}

fn executor_code() -> Bytes {
    parse_hex(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/artifacts/SettlementExecutor.bin"
    )))
}

fn signer(key: &str) -> PrivateKeySigner {
    key.parse().expect("anvil key")
}

fn provider_for(url: &Url, key: &str) -> impl Provider + Clone + use<> {
    ProviderBuilder::new()
        .wallet(EthereumWallet::from(signer(key)))
        .connect_http(url.clone())
}

/// Deploy `init_code` (creation bytecode + ABI-encoded constructor args).
async fn deploy<P: Provider>(provider: &P, init_code: Bytes) -> Address {
    let receipt = provider
        .send_transaction(TransactionRequest::default().with_deploy_code(init_code))
        .await
        .expect("send deploy")
        .get_receipt()
        .await
        .expect("deploy receipt");
    receipt.contract_address.expect("contract address")
}

fn concat_code(code: Bytes, args: Vec<u8>) -> Bytes {
    let mut v = code.to_vec();
    v.extend_from_slice(&args);
    Bytes::from(v)
}

async fn deploy_erc20<P: Provider>(provider: &P, symbol: &str) -> Address {
    // `decimals` is a uint8, but a uint8 and uint256 ABI-encode to the identical
    // 32-byte word, and `U256` implements `SolValue` (native `u8` does not).
    let args = (symbol.to_string(), symbol.to_string(), U256::from(18)).abi_encode_params();
    deploy(provider, concat_code(erc20_code(), args)).await
}

/// Deploy the real `DepositVault` from the binding's artifact bytecode, with `signer` as the
/// one key that approves withdrawals and settlements. A vault starts from a snapshot and later
/// ones come only from its credential manager.
async fn deploy_vault<P: Provider>(
    provider: &P,
    owner: Address,
    cred: Address,
    signer: Address,
) -> Address {
    *DepositVault::deploy(
        provider,
        owner,
        cred,
        GovernanceSnapshot::single_signer(signer, signer),
    )
    .await
    .expect("deploy vault")
    .address()
}

/// A proxy over `implementation`, initialized with `initialization`.
async fn deploy_proxy<P: Provider + Clone>(
    provider: &P,
    implementation: Address,
    initialization: Vec<u8>,
) -> Address {
    let factory = ERC1967ProxyFactory::deploy(provider.clone())
        .await
        .expect("deploy proxy factory");
    confirm(factory.deployProxy(implementation, initialization.into()))
        .await
        .decoded_log::<ProxyDeployed>()
        .expect("ProxyDeployed")
        .proxy
}

/// A vault proxy in `UNIVERSE_ID`, over an implementation from [`deploy_vault`].
async fn deploy_vault_proxy<P: Provider + Clone>(provider: &P) -> Address {
    let owner = signer(KEY_OWNER).address();
    let credential_manager = signer(KEY_ADMIN).address();
    let implementation =
        deploy_vault(provider, owner, credential_manager, credential_manager).await;
    let initialization = DepositVault::initializeCall {
        _settlementAdmin: owner,
        _credentialManager: credential_manager,
        _universeId: UNIVERSE_ID,
        _upgradeDelaySeconds: 0,
        genesis: GovernanceSnapshot::single_signer(credential_manager, credential_manager),
    }
    .abi_encode();
    deploy_proxy(provider, implementation, initialization).await
}

/// A forwarder factory proxy into `vault`, gated by `gate_admin` with its beta gate on.
async fn deploy_forwarder_factory<P: Provider + Clone>(
    provider: &P,
    vault: Address,
    gate_admin: Address,
) -> Address {
    let implementation = *DepositForwarderFactory::deploy(provider.clone())
        .await
        .expect("deploy forwarder factory")
        .address();
    let initialization = DepositForwarderFactory::initializeCall {
        vault_: vault,
        wrappedNative_: Address::ZERO,
        gateAdmin_: gate_admin,
        betaGateEnabled_: true,
        universeId_: UNIVERSE_ID,
        upgradeDelaySeconds_: 0,
    }
    .abi_encode();
    deploy_proxy(provider, implementation, initialization).await
}

async fn confirm<P: Provider, D: CallDecoder>(call: CallBuilder<P, D>) -> TransactionReceipt {
    call.send()
        .await
        .expect("send transaction")
        .get_receipt()
        .await
        .expect("transaction receipt")
}

async fn set_depositor_status<P: Provider>(
    provider: &P,
    vault: Address,
    depositor: Address,
    allowed: bool,
) {
    confirm(DepositVault::new(vault, provider).setDepositorStatus(depositor, allowed)).await;
}

struct DepositAddressSetup<P> {
    anvil: AnvilInstance,
    owner: P,
    vault: Address,
    factory: Address,
}

/// A vault with an approved forwarder factory whose beta gate admits `USER`, `None` without anvil.
async fn set_up_deposit_addresses() -> Option<DepositAddressSetup<impl Provider + Clone>> {
    let anvil = try_anvil()?;
    let owner = provider_for(&anvil.endpoint_url(), KEY_OWNER);
    let vault = deploy_vault_proxy(&owner).await;
    let factory = deploy_forwarder_factory(&owner, vault, signer(KEY_OWNER).address()).await;
    set_depositor_status(&owner, vault, factory, true).await;
    confirm(DepositForwarderFactory::new(factory, &owner).setBetaAllowed(vec![USER], true)).await;
    Some(DepositAddressSetup {
        anvil,
        owner,
        vault,
        factory,
    })
}

/// `user`'s deposit address at `DEPOSIT_ADDRESS_INDEX` as the deposit sweeper lists it.
async fn build_deposit_address<P: Provider>(
    provider: &P,
    factory: Address,
    user: B256,
) -> DepositAddress {
    let address = DepositForwarderFactory::new(factory, provider)
        .addressOf(user, DEPOSIT_ADDRESS_INDEX)
        .call()
        .await
        .expect("addressOf");
    DepositAddress {
        chain_id: CHAIN_ID,
        index: DEPOSIT_ADDRESS_INDEX,
        address,
        factory: Some(factory),
        retired: false,
    }
}

/// Left-align an EVM address into a 32-byte word (the manager's `target` field).
fn addr_word(addr: Address) -> B256 {
    let mut w = [0u8; 32];
    w[..20].copy_from_slice(addr.as_slice());
    B256::from(w)
}

/// The 32-byte secp256k1 secret behind an anvil dev key (for [`ApprovalSigner`]).
fn secret_bytes(key: &str) -> [u8; 32] {
    let s = key.strip_prefix("0x").unwrap_or(key);
    let v = hex::decode(s).expect("hex key");
    v.try_into().expect("32-byte key")
}

fn try_anvil() -> Option<AnvilInstance> {
    Anvil::new().try_spawn().ok()
}

const ONE: u128 = 1_000_000_000_000_000_000; // 1e18
const USER: B256 = B256::repeat_byte(0x01);
const SETTLER: B256 = B256::repeat_byte(0x05);

/// Guards against the client's signing constants drifting from the contract:
/// asserts them against the deployed vault's own public typehash.
#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_settlement_typehash_matches_deployed_vault() {
    let Some(anvil) = try_anvil() else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let url = anvil.endpoint_url();
    let owner = provider_for(&url, KEY_OWNER);
    let vault = deploy_vault(
        &owner,
        signer(KEY_OWNER).address(),
        signer(KEY_ADMIN).address(),
        signer(KEY_ADMIN).address(),
    )
    .await;

    let on_chain = DepositVault::new(vault, &owner)
        .SETTLEMENT_TYPEHASH()
        .call()
        .await
        .unwrap();
    assert_eq!(on_chain, keccak256("SettlementApprovalV2"));
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_deposit_credits_the_vault() {
    let Some(anvil) = try_anvil() else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let url = anvil.endpoint_url();
    let owner = provider_for(&url, KEY_OWNER);
    let depositor = provider_for(&url, KEY_DEPOSITOR);
    let depositor_addr = signer(KEY_DEPOSITOR).address();
    let cred = signer(KEY_ADMIN).address();

    let token = deploy_erc20(&owner, "TKN").await;
    let vault = deploy_vault(&owner, signer(KEY_OWNER).address(), cred, cred).await;

    // Allow the depositor and fund + approve.
    set_depositor_status(&owner, vault, depositor_addr, true).await;
    let amount = U256::from(10 * ONE);
    let erc20 = Erc20::new(token, &depositor);
    confirm(erc20.mint(depositor_addr, amount)).await;
    confirm(erc20.approve(vault, amount)).await;

    let mgr = DepositManager::new(depositor, vault, USER);
    mgr.deposit(DepositArgs {
        token,
        amount,
        user: Some(USER),
        wait: true,
    })
    .await
    .unwrap();

    let vault_bal = Erc20::new(token, &owner)
        .balanceOf(vault)
        .call()
        .await
        .unwrap();
    assert_eq!(vault_bal, amount);
    let count = DepositVault::new(vault, &owner)
        .depositCounts(USER)
        .call()
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_withdraw_pays_out_with_admin_signature() {
    let Some(anvil) = try_anvil() else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let url = anvil.endpoint_url();
    let owner = provider_for(&url, KEY_OWNER);
    let caller = provider_for(&url, KEY_EXECUTOR); // any sender can submit withdraw
    let admin = ApprovalSigner::from_secret(&secret_bytes(KEY_ADMIN)).unwrap();

    let token = deploy_erc20(&owner, "TKN").await;
    // The credential manager and the withdrawal signer are the same account here.
    let vault = deploy_vault(
        &owner,
        signer(KEY_OWNER).address(),
        admin.address(),
        admin.address(),
    )
    .await;
    let domain_separator = DepositVault::new(vault, &owner)
        .domainSeparator()
        .call()
        .await
        .unwrap();
    assert_eq!(domain_separator, vault_domain_separator(vault, CHAIN_ID));
    let amount = U256::from(7 * ONE);
    confirm(Erc20::new(token, &owner).mint(vault, amount)).await;

    let target = signer(KEY_DEPOSITOR).address();
    let valid_until = U256::from(4_000_000_000u64);
    let epoch_hash = B256::repeat_byte(0x11);
    let signature = admin.sign_withdrawal(&UnsignedWithdrawal {
        vault,
        chain_id: CHAIN_ID,
        user: USER,
        token,
        amount,
        nonce: 0,
        valid_until,
        epoch_hash,
        target,
    });

    let mgr = WithdrawalManager::new(caller, vault, USER);
    mgr.execute_withdrawal(ExecuteWithdrawalArgs {
        info: WithdrawalInfo {
            asset: token,
            nonce: 0,
            target: addr_word(target),
            chain_id: CHAIN_ID,
        },
        approvals: vec![WithdrawalApproval {
            signature,
            expiry: 4_000_000_000,
            epoch_hash,
            amount,
        }],
        target: None, // defaults to info.target as an EVM address
        user: Some(USER),
        wait: true,
    })
    .await
    .unwrap();

    let recipient_bal = Erc20::new(token, &owner)
        .balanceOf(target)
        .call()
        .await
        .unwrap();
    assert_eq!(recipient_bal, amount);
    let count = mgr.get_withdrawal_count(Some(USER)).await.unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_atomic_settlement_swaps_tokens() {
    let Some(anvil) = try_anvil() else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let url = anvil.endpoint_url();
    let owner = provider_for(&url, KEY_OWNER);
    let exec_caller = provider_for(&url, KEY_EXECUTOR);
    let admin = ApprovalSigner::from_secret(&secret_bytes(KEY_ADMIN)).unwrap();

    let token_in = deploy_erc20(&owner, "IN").await;
    let token_out = deploy_erc20(&owner, "OUT").await;
    // The credential manager and the withdrawal signer are the same account here.
    let vault = deploy_vault(
        &owner,
        signer(KEY_OWNER).address(),
        admin.address(),
        admin.address(),
    )
    .await;
    let executor = deploy(&owner, executor_code()).await;

    let amount_in = U256::from(3 * ONE);
    let amount_out = U256::from(2 * ONE);
    // Vault holds tokenOut to pay; executor holds tokenIn to deliver.
    confirm(Erc20::new(token_out, &owner).mint(vault, amount_out)).await;
    confirm(Erc20::new(token_in, &owner).mint(executor, amount_in)).await;
    confirm(DepositVault::new(vault, &owner).addSettlerExecutor(SETTLER, executor)).await;

    let valid_until = U256::from(4_000_000_000u64);
    let signature = admin.sign_settlement(&UnsignedSettlement {
        vault,
        chain_id: CHAIN_ID,
        user: USER,
        settler: SETTLER,
        account_index: 0,
        token_in,
        token_out,
        amount_in,
        amount_out,
        mode: SettlementMode::Spot,
        nonce: 0,
        valid_until,
    });
    // The executor callback returns the required amountIn (ABI-encoded uint256).
    let data = Bytes::from(amount_in.to_be_bytes::<32>().to_vec());

    let order = Executor::Settlement {
        tokenOut: token_out,
        amountOut: amount_out,
        tokenIn: token_in,
        amountIn: amount_in,
        mode: settlement_mode_id(SettlementMode::Spot),
        user: USER,
        account: 0,
        nonce: 0,
        validUntil: valid_until,
    };
    confirm(Executor::new(executor, &exec_caller).run(vault, order, SETTLER, data, signature))
        .await;

    // Executor received tokenOut; vault received tokenIn.
    let exec_out = Erc20::new(token_out, &owner)
        .balanceOf(executor)
        .call()
        .await
        .unwrap();
    assert_eq!(exec_out, amount_out);
    let vault_in = Erc20::new(token_in, &owner)
        .balanceOf(vault)
        .call()
        .await
        .unwrap();
    assert_eq!(vault_in, amount_in);

    // The SettlementManager read path sees the bumped nonce.
    let mgr = SettlementManager::new(owner, vault, USER);
    assert_eq!(mgr.get_settlement_count(Some(USER), 0).await.unwrap(), 1);
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_verify_deposit_address() {
    let Some(DepositAddressSetup {
        anvil: _anvil,
        owner,
        vault,
        factory,
    }) = set_up_deposit_addresses().await
    else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let deposit_address = build_deposit_address(&owner, factory, USER).await;

    DepositManager::new(owner, vault, USER)
        .verify_deposit_address(&deposit_address, None)
        .await
        .expect("USER's deposit address verifies");
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_verify_deposit_address_beta_gate_disabled() {
    let Some(DepositAddressSetup {
        anvil: _anvil,
        owner,
        vault,
        factory,
    }) = set_up_deposit_addresses().await
    else {
        eprintln!("anvil not found; skipping");
        return;
    };
    confirm(DepositForwarderFactory::new(factory, &owner).disableBetaGate()).await;
    let unlisted_deposit_address = build_deposit_address(&owner, factory, SETTLER).await;

    DepositManager::new(owner, vault, USER)
        .verify_deposit_address(&unlisted_deposit_address, Some(SETTLER))
        .await
        .expect("an unlisted user verifies with the beta gate off");
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_verify_deposit_address_refused() {
    let Some(DepositAddressSetup {
        anvil: _anvil,
        owner,
        vault,
        factory,
    }) = set_up_deposit_addresses().await
    else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let other_vault = deploy_vault_proxy(&owner).await;
    let other_vault_factory =
        deploy_forwarder_factory(&owner, other_vault, signer(KEY_OWNER).address()).await;
    set_depositor_status(&owner, vault, other_vault_factory, true).await;
    let manager = DepositManager::new(owner.clone(), vault, USER);
    let deposit_address = build_deposit_address(&owner, factory, USER).await;

    let other_index = DepositAddress {
        index: DEPOSIT_ADDRESS_INDEX + 1,
        ..deposit_address.clone()
    };
    let error = manager.verify_deposit_address(&other_index, None).await;
    assert!(
        matches!(error, Err(DepositAddressError::AddressMismatch { .. })),
        "{error:?}"
    );

    let unlisted_deposit_address = build_deposit_address(&owner, factory, SETTLER).await;
    let error = manager
        .verify_deposit_address(&unlisted_deposit_address, Some(SETTLER))
        .await;
    assert!(
        matches!(error, Err(DepositAddressError::BetaGateBlocked { .. })),
        "{error:?}"
    );

    let other_vault_address = build_deposit_address(&owner, other_vault_factory, USER).await;
    let error = manager
        .verify_deposit_address(&other_vault_address, None)
        .await;
    assert!(
        matches!(error, Err(DepositAddressError::FactoryVaultMismatch { .. })),
        "{error:?}"
    );

    set_depositor_status(&owner, vault, factory, false).await;
    let error = manager.verify_deposit_address(&deposit_address, None).await;
    assert!(
        matches!(error, Err(DepositAddressError::FactoryNotApproved { .. })),
        "{error:?}"
    );
}

#[tokio::test]
#[ignore = "requires anvil (Foundry) on PATH; run with --ignored"]
async fn test_verify_deposit_address_unverifiable() {
    let Some(anvil) = try_anvil() else {
        eprintln!("anvil not found; skipping");
        return;
    };
    let owner = provider_for(&anvil.endpoint_url(), KEY_OWNER);
    let manager = DepositManager::new(owner, Address::repeat_byte(0x0a), USER);
    let deposit_address = DepositAddress {
        chain_id: CHAIN_ID,
        index: DEPOSIT_ADDRESS_INDEX,
        address: Address::repeat_byte(0x0b),
        factory: Some(Address::repeat_byte(0x0c)),
        retired: false,
    };

    let other_chain = DepositAddress {
        chain_id: CHAIN_ID + 1,
        ..deposit_address.clone()
    };
    let error = manager.verify_deposit_address(&other_chain, None).await;
    assert!(
        matches!(error, Err(DepositAddressError::WrongChain { .. })),
        "{error:?}"
    );

    let no_factory = DepositAddress {
        factory: None,
        ..deposit_address
    };
    let error = manager.verify_deposit_address(&no_factory, None).await;
    assert!(
        matches!(error, Err(DepositAddressError::NoFactory { .. })),
        "{error:?}"
    );
}
