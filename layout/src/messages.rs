//! The status messages, one string per row.
//!
//! Written for the smallest grid, the HUB75's 3 rows of 10. Every message
//! goes in [`ALL_MESSAGES`], which a compile-time check fits to each grid.

pub const WAITING_FOR_SELECTION: &[&str] = &["WAITING", "FOR", "SELECTION"];
pub const LOADING: &[&str] = &["LOADING"];
pub const NETWORK_ERROR: &[&str] = &["NETWORK", "ERROR"];
pub const CONFIG_ERROR: &[&str] = &["CONFIG", "ERROR"];
pub const NO_FRAME_SINCE_BOOT: &[&str] = &["WAITING", "FOR DATA"];
/// No valid frame for longer than the stale timeout.
pub const STALE: &[&str] = &["NO DATA"];

/// Every message above, for the compile-time fit check.
pub const ALL_MESSAGES: [&[&str]; 6] = [
    WAITING_FOR_SELECTION,
    LOADING,
    NETWORK_ERROR,
    CONFIG_ERROR,
    NO_FRAME_SINCE_BOOT,
    STALE,
];
