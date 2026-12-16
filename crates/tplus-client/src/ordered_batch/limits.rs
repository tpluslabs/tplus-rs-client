use std::time::Duration;

/// The most actions one ordered batch takes.
pub const ORDERED_BATCH_MAX_ACTIONS: usize = 50;
/// How long one step may take by default, including a created order's wait to fill.
pub const ORDERED_BATCH_ACTION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a whole ordered batch may take by default.
pub const ORDERED_BATCH_TIMEOUT: Duration = Duration::from_secs(300);
/// How often a created order's fill is checked by default.
pub const ORDERED_BATCH_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// The shortest poll interval a batch takes.
pub const ORDERED_BATCH_MIN_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Deadlines and pacing of an ordered batch. [`Default`] gives the `ORDERED_BATCH_*` values.
#[derive(Clone, Copy, Debug)]
pub struct OrderedBatchLimits {
    /// How long one step may take, including the wait for a created order to fill.
    pub action_timeout: Duration,
    /// How long the whole batch may take.
    pub batch_timeout: Duration,
    /// How often to check whether a created order has filled.
    pub poll_interval: Duration,
}

impl Default for OrderedBatchLimits {
    fn default() -> Self {
        Self {
            action_timeout: ORDERED_BATCH_ACTION_TIMEOUT,
            batch_timeout: ORDERED_BATCH_TIMEOUT,
            poll_interval: ORDERED_BATCH_POLL_INTERVAL,
        }
    }
}
