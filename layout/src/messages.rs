pub const WAITING_FOR_SELECTION: &[&str] = &["Waiting", "For", "Selection"];
pub const LOADING: &[&str] = &["Loading"];
pub const NETWORK_ERROR: &[&str] = &["Network", "Error"];
pub const CONFIG_ERROR: &[&str] = &["Config", "Error"];
pub const NO_FRAME_SINCE_BOOT: &[&str] = &["No Frame", "Since", "Boot"];
pub const STALE: &[&str] = &["No Data"];

pub const ALL_MESSAGES: [&[&str]; 6] = [
    WAITING_FOR_SELECTION,
    LOADING,
    NETWORK_ERROR,
    CONFIG_ERROR,
    NO_FRAME_SINCE_BOOT,
    STALE,
];
