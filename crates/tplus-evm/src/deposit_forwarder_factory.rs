//! `DepositForwarderFactory` binding, from the committed Foundry artifact.

pub use self::DepositForwarderFactory::DepositForwarderFactoryInstance;
use alloy::sol;

sol!(
    #[sol(rpc)]
    #[derive(Debug)]
    #[allow(missing_docs, clippy::too_many_arguments)]
    DepositForwarderFactory,
    "src/DepositForwarderFactory.json"
);

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::primitives::keccak256;
    use alloy::sol_types::SolCall;

    #[test]
    fn test_address_of_selector() {
        assert_eq!(
            DepositForwarderFactory::addressOfCall::SELECTOR,
            keccak256("addressOf(bytes32,uint32)")[..4]
        );
    }
}
