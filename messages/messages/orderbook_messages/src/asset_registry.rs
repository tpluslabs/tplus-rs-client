/// Divide by this value when applying risk params for accurate scaling ((x * 50) / 100) for %50.
pub const RISK_PARAM_SCALING_DENOMINATOR: u8 = 100;

/// Divide by this value when applying skew risk params for accurate scaling ((x * 500_000) / 1_000_000) for %50.
pub const RISK_PARAM_RATE_SCALING_DENOMINATOR: u32 = 1_000_000;

// The default buffer multiple value (1.2x) using the risk parameter scaling.
pub const DEFAULT_BUFFER_MULTIPLE: u32 = 1_200_000;
