//! All types of blockchain transactions. These are included outside their respective
//! feature flags in blockchain-client-messages to support permissionless request data.

use crate::ChainId;
use crate::Nonce;
use crate::chainid::{ChainIdentifiable, ChainRoute};
use alloy_primitives::{Address, Bytes, ChainId as AlloyChainId, U256};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fmt::{Display, Formatter};

#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct EvmChainTransaction {
    // NOTE: `chain_id` is not optional like it is for Alloy's transaction request
    //   because the CE needs to know which chain client responses are coming from.
    #[musli(name = 0)]
    pub chain_id: u64,
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    pub data: Option<Bytes>,
    #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
    pub from: Option<Address>,
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    pub gas: Option<u64>,
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    pub gas_price: Option<u128>,
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    pub max_fee_per_gas: Option<u128>,
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    pub max_priority_fee_per_gas: Option<u128>,
    #[musli(name = 7, default, skip_encoding_if = Option::is_none)]
    pub nonce: Option<Nonce>,
    #[musli(name = 8, default, skip_encoding_if = Option::is_none)]
    pub to: Option<Address>,
    #[musli(name = 9, default, skip_encoding_if = Option::is_none)]
    pub value: Option<U256>,
    #[musli(name = 10, default, skip_encoding_if = Option::is_none)]
    pub signature: Option<Vec<u8>>,
}

impl EvmChainTransaction {
    pub fn new(
        chain_id: AlloyChainId,
        sender: Option<Address>,
        receiver: Option<Address>,
        data: Option<Bytes>,
        nonce: Option<Nonce>,
        gas_limit: Option<u64>,
        max_fee_per_gas: Option<u128>,
        max_priority_fee_per_gas: Option<u128>,
    ) -> Self {
        Self {
            chain_id,
            data,
            from: sender,
            to: receiver,
            nonce,
            gas: gas_limit,
            gas_price: None,
            max_fee_per_gas,
            max_priority_fee_per_gas,
            value: None,
            signature: None,
        }
    }
}

impl Display for EvmChainTransaction {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "EvmChainTransaction {{ chain_id: {}, to: {}, data: {} }}",
            self.chain_id,
            self.to
                .map(|addr| format!("{addr:#x}"))
                .unwrap_or_else(|| "None".to_string()),
            self.data
                .as_ref()
                .map(|d| alloy_primitives::hex::encode(d).to_string())
                .unwrap_or_else(|| "None".to_string()),
        )
    }
}

impl ChainIdentifiable for EvmChainTransaction {
    fn chain_id(&self) -> ChainId {
        ChainId::evm(self.chain_id)
    }

    fn matches_chain(&self, routing_id: ChainRoute, vm_id: u64) -> bool {
        routing_id as u8 == ChainRoute::EVM as u8 && self.chain_id == vm_id
    }
}
