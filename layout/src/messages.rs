//! The status messages, one string per row.
//!
//! Written for the smallest grid, the HUB75's 3 rows of 10. Every message
//! goes in [`ALL_MESSAGES`], which a compile-time check fits to each grid.

pub const WAITING_FOR_SELECTION: &[&str] = &["Waiting", "For", "Selection"];
pub const LOADING: &[&str] = &["Loading"];
pub const NETWORK_ERROR: &[&str] = &["Network", "Error"];
pub const CONFIG_ERROR: &[&str] = &["Config", "Error"];
pub const NO_FRAME_SINCE_BOOT: &[&str] = &["No Frame", "Since", "Boot"];
/// No valid frame for longer than the stale timeout.
pub const STALE: &[&str] = &["No Data"];

/// Every message above, for the compile-time fit check.
pub const ALL_MESSAGES: [&[&str]; 6] = [
    WAITING_FOR_SELECTION,
    LOADING,
    NETWORK_ERROR,
    CONFIG_ERROR,
    NO_FRAME_SINCE_BOOT,
    STALE,
];
