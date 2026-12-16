use orderbook_messages::user_requests::SettlementMode;

/// The vault's on-chain id for a `SettlementMode`, which differs from its declaration order.
pub fn settlement_mode_id(mode: SettlementMode) -> u8 {
    match mode {
        SettlementMode::Spot => 0,
        SettlementMode::Margin => 1,
    }
}

/// The `SettlementMode` for a vault's on-chain mode id.
pub fn settlement_mode_from_id(id: u8) -> anyhow::Result<SettlementMode> {
    match id {
        0 => Ok(SettlementMode::Spot),
        1 => Ok(SettlementMode::Margin),
        other => anyhow::bail!("invalid settlement mode: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settlement_mode_id_round_trip() {
        for mode in [SettlementMode::Spot, SettlementMode::Margin] {
            assert_eq!(
                settlement_mode_from_id(settlement_mode_id(mode)).ok(),
                Some(mode)
            );
        }
        assert_eq!(settlement_mode_id(SettlementMode::Spot), 0);
        assert!(settlement_mode_from_id(2).is_err());
    }
}
