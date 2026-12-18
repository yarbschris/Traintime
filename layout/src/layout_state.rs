//! What the sign knows: the last good frame from the server, or that none
//! has arrived yet.
//!
//! Stale is not a state here. Whether the last frame is too old depends on
//! the time, so it's worked out when the screen is drawn, from
//! `received_at_ms` and the current time; storing it as well would be a
//! second copy of the same fact that could fall out of step.
//!
//! All times are milliseconds from the Pico's monotonic clock (time since
//! boot), the same clock for the receive stamp and for the current time.
//! A current time earlier than the stamp counts as no time passed: with a
//! monotonic clock that only happens when a frame was stamped just after the
//! current time was read.

use protocol::client_display::ClientDisplay;

/// The sign's state, before the time is taken into account.
///
/// Only valid frames change it. A frame that fails to decode is dropped,
/// and the state keeps the last good one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "no heap to box into; a struct of status + arrivals would be the same size"
)]
pub enum LayoutState {
    /// The last valid frame from the server.
    Received {
        /// What the server asked the sign to show: arrivals, or a status.
        client_display: ClientDisplay,
        /// When the frame arrived, in milliseconds from the Pico's monotonic
        /// clock: the same clock that supplies the current time.
        received_at_ms: u64,
    },
    /// No valid frame since the Pico started.
    NoFrameSinceBoot,
}
