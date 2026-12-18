//! Turns what the sign should show into a grid of characters.
//!
//! Layout sits between the [`protocol`] crate, which carries arrivals and
//! status from the server, and the display drivers. It decides what goes
//! where; it knows nothing about pixels, fonts or hardware. A driver draws
//! one glyph per [`screen::Cell`] and picks its colors from the cell's
//! [`screen::Kind`].
//!
//! It's `no_std`, so the same code runs on the Pico and in host tools, and
//! every rule is tested on the host.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod draw;
pub mod layout_state;
pub mod messages;
pub mod screen;
