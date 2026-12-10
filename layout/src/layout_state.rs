use protocol::client_display::ClientDisplay;

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "no heap to box into; a struct of status + arrivals would be the same size"
)]
pub enum LayoutState {
    Received {
        client_display: ClientDisplay,
        /// Client System Clock at the time the frame was received
        received_at_ms: u64,
    },
    NoFrameSinceBoot,
}
