//! Turns the UART byte stream into [`ClientDisplay`]s.
//!
//! Bytes arrive in whatever chunks the UART hands over: half a frame, several
//! frames, or the end of one and the start of the next. [`Accumulator`] keeps
//! the bytes of the current frame until a [`DELIMITER`], then decodes them
//! with [`frame::decode`].
//!
//! The accumulator never reads the UART itself. The caller reads, then passes
//! each chunk to [`Accumulator::feed`], so the same code works with blocking,
//! interrupt-driven or async reads, and in tests with plain byte slices.
//!
//! # Examples
//!
//! The read loop: feed a chunk, handle what comes out, and feed whatever is
//! left until the chunk is used up.
//!
//! ```
//! use protocol::accumulator::{Accumulator, FeedResult};
//! use protocol::client_display::ClientDisplay;
//!
//! let mut acc = Accumulator::new();
//! let mut shown = None;
//!
//! // One read: a whole WaitingForSelection frame, then the start of the next
//! let chunk = [0x00, 0x02, 0x01, 0x05, 0xBE, 0x23, 0xC2, 0x58, 0x00, 0x00, 0x07];
//!
//! let mut rest = &chunk[..];
//! loop {
//!     rest = match acc.feed(rest) {
//!         FeedResult::Consumed => break,
//!         FeedResult::Success { data, remaining } => {
//!             shown = Some(data);
//!             remaining
//!         }
//!         FeedResult::DecodeError { remaining, .. } => remaining,
//!         FeedResult::OverFull { remaining } => remaining,
//!     };
//! }
//!
//! assert_eq!(shown, Some(ClientDisplay::WaitingForSelection));
//! // The next frame's code byte waits in `acc` for the next read.
//! // (Its leading delimiter ended an empty frame, which was skipped.)
//! ```

use crate::{
    DELIMITER, MAX_FRAME_LEN,
    client_display::ClientDisplay,
    frame::{self, DecodeError},
};

/// What one call to [`Accumulator::feed`] found.
///
/// Every variant but [`Consumed`](FeedResult::Consumed) stops partway through
/// the input and hands back the bytes it didn't look at as `remaining`, which
/// may hold more frames. Feed `remaining` until the result is `Consumed`.
#[must_use = "dropping the result loses the frame and the bytes after it"]
#[derive(Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "returned by value and matched straight away, never stored; \
              the caller needs room for a ClientDisplay either way"
)]
pub enum FeedResult<'a> {
    /// Every byte was used with nothing to report. The accumulator keeps any
    /// partial frame for the next call.
    Consumed,
    /// The current frame grew past [`MAX_FRAME_LEN`] without a delimiter. It
    /// can't be a valid frame, so the accumulator drops it, along with every
    /// byte up to and including the next delimiter, which may arrive in a
    /// later call. Reported once per oversized frame, when the buffer fills.
    OverFull {
        /// The input after the byte that didn't fit.
        remaining: &'a [u8],
    },
    /// A frame ended, but [`frame::decode`] rejected it. The frame is dropped:
    /// the next good frame replaces it.
    DecodeError {
        /// Why the frame was rejected.
        error: DecodeError,
        /// The input after the frame's delimiter.
        remaining: &'a [u8],
    },
    /// A frame ended and decoded.
    Success {
        /// The decoded display.
        data: ClientDisplay,
        /// The input after the frame's delimiter.
        remaining: &'a [u8],
    },
}

/// Collects UART bytes into frames and decodes them.
///
/// Holds up to [`MAX_FRAME_LEN`] bytes of the current frame. See the
/// [module docs](self) for the read loop.
pub struct Accumulator {
    buf: [u8; MAX_FRAME_LEN],
    len: usize,
    overflowed: bool,
}

impl Accumulator {
    /// An accumulator with no bytes yet.
    ///
    /// `const`, so the firmware can keep one in a `static`.
    pub const fn new() -> Self {
        Accumulator {
            buf: [0u8; MAX_FRAME_LEN],
            len: 0,
            overflowed: false,
        }
    }

    /// Adds `buf` to the current frame, stopping at the first thing to report.
    ///
    /// Returns when a frame ends (at a [`DELIMITER`]) or overflows, with the
    /// bytes after that point as `remaining`, or with
    /// [`Consumed`](FeedResult::Consumed) once all of `buf` is used. Where the
    /// chunks split the stream doesn't matter: the same bytes give the same
    /// results whether they come one at a time or all at once.
    ///
    /// Empty frames, a delimiter with nothing since the last one, are skipped
    /// without a result. They aren't errors: an idle line, or a sender that
    /// puts a delimiter before each frame to force a resync, sends them.
    ///
    /// Bytes before the first delimiter, such as the end of a frame the Pico
    /// started listening partway through, come out as one
    /// [`DecodeError`](FeedResult::DecodeError), and the frames after it decode.
    pub fn feed<'a>(&mut self, buf: &'a [u8]) -> FeedResult<'a> {
        for (i, &byte) in buf.iter().enumerate() {
            if byte == DELIMITER {
                if self.overflowed {
                    self.overflowed = false;
                    self.len = 0;
                    continue;
                }

                let len = core::mem::take(&mut self.len);
                if len < 1 {
                    continue;
                }

                match frame::decode(&mut self.buf[..len]) {
                    Ok(client_display) => {
                        return FeedResult::Success {
                            data: client_display,
                            remaining: &buf[i + 1..],
                        };
                    }
                    Err(error) => {
                        return FeedResult::DecodeError {
                            error,
                            remaining: &buf[i + 1..],
                        };
                    }
                }
            }

            if self.overflowed {
                continue;
            }

            match self.buf.get_mut(self.len) {
                Some(entry) => {
                    *entry = byte;
                    self.len += 1;
                }
                None => {
                    self.overflowed = true;
                    return FeedResult::OverFull {
                        remaining: &buf[i + 1..],
                    };
                }
            }
        }
        FeedResult::Consumed
    }
}

impl Default for Accumulator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        arrival::{Arrival, MAX_HEADSIGN_LEN, MAX_ROUTE_ID_LEN},
        client_display::{ArrivalList, MAX_ARRIVALS},
        frame::MAX_BYTES_ON_WIRE,
    };

    /// What one `feed` call reported. The tests only look at these, so
    /// changing what `feed` returns only means changing `feed_chunks`.
    #[derive(Debug, PartialEq)]
    #[expect(
        clippy::large_enum_variant,
        reason = "test-only, and boxing the display would clutter every expected value"
    )]
    enum Event {
        Frame(ClientDisplay),
        Rejected(DecodeError),
        Overflow,
    }

    /// Chunk sizes every stream is fed in: one byte at a time, odd sizes that
    /// split frames in different places, sizes around a full frame with and
    /// without its delimiters, and the whole stream at once.
    const CHUNK_SIZES: [usize; 11] = [
        1,
        2,
        3,
        7,
        64,
        255,
        MAX_FRAME_LEN - 1,
        MAX_FRAME_LEN,
        MAX_BYTES_ON_WIRE - 1,
        MAX_BYTES_ON_WIRE,
        usize::MAX,
    ];

    /// Feeds each chunk to `acc`, calling `feed` again on whatever it hands
    /// back until the chunk is used up, the way the firmware's read loop will.
    fn feed_chunks<'c>(
        acc: &mut Accumulator,
        chunks: impl IntoIterator<Item = &'c [u8]>,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        for chunk in chunks {
            let mut rest = chunk;
            loop {
                let (event, remaining) = match acc.feed(rest) {
                    FeedResult::Consumed => break,
                    FeedResult::Success { data, remaining } => (Event::Frame(data), remaining),
                    FeedResult::DecodeError { error, remaining } => {
                        (Event::Rejected(error), remaining)
                    }
                    FeedResult::OverFull { remaining } => (Event::Overflow, remaining),
                };
                // Without this, a `remaining` that doesn't move hangs the test.
                let consumed = rest.len() - remaining.len();
                assert!(
                    consumed > 0,
                    "feed returned {event:?} without consuming a byte"
                );
                assert!(
                    core::ptr::eq(remaining, &rest[consumed..]),
                    "remaining isn't the tail of the input"
                );
                events.push(event);
                rest = remaining;
            }
        }
        events
    }

    fn feed_in_chunks_of(bytes: &[u8], size: usize) -> Vec<Event> {
        feed_chunks(
            &mut Accumulator::new(),
            bytes.chunks(size.min(bytes.len().max(1))),
        )
    }

    /// Feeds `bytes` in every size in `CHUNK_SIZES` and checks each gives
    /// `expected`: where the reads happen to split the stream must not matter.
    fn assert_events(bytes: &[u8], expected: &[Event]) {
        for size in CHUNK_SIZES {
            assert_eq!(feed_in_chunks_of(bytes, size), expected, "chunks of {size}");
        }
    }

    fn frames(events: Vec<ClientDisplay>) -> Vec<Event> {
        events.into_iter().map(Event::Frame).collect()
    }

    fn encode_to_vec(display: &ClientDisplay) -> Vec<u8> {
        let mut out = [0u8; MAX_BYTES_ON_WIRE];
        frame::encode(display, &mut out).unwrap().to_vec()
    }

    /// `display` on the wire without its leading delimiter, so it can be glued
    /// onto other bytes.
    fn without_leading_delimiter(display: &ClientDisplay) -> Vec<u8> {
        let on_wire = encode_to_vec(display);
        on_wire.strip_prefix(&[DELIMITER]).unwrap().to_vec()
    }

    fn stream(displays: &[ClientDisplay]) -> Vec<u8> {
        displays.iter().flat_map(encode_to_vec).collect()
    }

    fn arrivals(arrivals: &[Arrival]) -> ClientDisplay {
        ClientDisplay::Arrivals(ArrivalList::soonest(arrivals.iter().cloned()))
    }

    fn pelham() -> ClientDisplay {
        arrivals(&[
            Arrival::new("6", "Pelham Bay Park", 4, Some(-90)).unwrap(),
            Arrival::new("GS", "Grand Central-42 St", 0, None).unwrap(),
        ])
    }

    /// Encodes to exactly `MAX_BYTES_ON_WIRE`: `MAX_FRAME_LEN` bytes and the
    /// delimiter.
    fn worst_case() -> ClientDisplay {
        let arrival = Arrival::new(
            &"R".repeat(MAX_ROUTE_ID_LEN),
            &"a".repeat(MAX_HEADSIGN_LEN),
            u16::MAX,
            Some(i16::MIN),
        )
        .unwrap();
        arrivals(&vec![arrival; MAX_ARRIVALS])
    }

    fn displays() -> Vec<ClientDisplay> {
        vec![
            ClientDisplay::WaitingForSelection,
            ClientDisplay::Loading,
            ClientDisplay::NetworkError,
            ClientDisplay::ConfigError,
            arrivals(&[]),
            pelham(),
            worst_case(),
        ]
    }

    /// `MAX_FRAME_LEN + 1` bytes with no delimiter: one byte too many.
    fn oversized() -> Vec<u8> {
        vec![0x01; MAX_FRAME_LEN + 1]
    }

    // Frames

    #[test]
    fn empty_input_reports_nothing() {
        assert_eq!(feed_chunks(&mut Accumulator::new(), [&[][..]]), []);
    }

    #[test]
    fn a_frame_without_its_delimiter_reports_nothing_yet() {
        let bytes = encode_to_vec(&ClientDisplay::Loading);
        let without_delimiter = &bytes[..bytes.len() - 1];

        assert_events(without_delimiter, &[]);
    }

    #[test]
    fn a_frame_completes_when_its_delimiter_arrives_in_a_later_feed() {
        let bytes = encode_to_vec(&pelham());
        let (body, delimiter) = bytes.split_at(bytes.len() - 1);
        let mut acc = Accumulator::new();

        assert_eq!(feed_chunks(&mut acc, [body]), []);
        assert_eq!(feed_chunks(&mut acc, [delimiter]), frames(vec![pelham()]));
    }

    #[test]
    fn every_display_comes_out_of_its_frame() {
        for display in displays() {
            assert_events(&encode_to_vec(&display), &frames(vec![display]));
        }
    }

    #[test]
    fn a_frame_split_at_any_point_decodes() {
        let bytes = encode_to_vec(&pelham());
        for split in 0..=bytes.len() {
            let (first, second) = bytes.split_at(split);
            let events = feed_chunks(&mut Accumulator::new(), [first, second]);
            assert_eq!(events, frames(vec![pelham()]), "split at {split}");
        }
    }

    #[test]
    fn several_frames_in_one_feed_all_come_out_in_order() {
        assert_events(&stream(&displays()), &frames(displays()));
    }

    #[test]
    fn a_short_frame_after_a_long_one_decodes() {
        // Leftovers of the long frame must not leak into the short one.
        let sequence = vec![
            worst_case(),
            ClientDisplay::Loading,
            pelham(),
            ClientDisplay::Loading,
        ];

        assert_events(&stream(&sequence), &frames(sequence));
    }

    #[test]
    fn the_same_display_twice_comes_out_twice() {
        let sequence = vec![pelham(), pelham()];

        assert_events(&stream(&sequence), &frames(sequence));
    }

    #[test]
    fn a_frame_of_exactly_max_frame_len_fits() {
        let bytes = encode_to_vec(&worst_case());
        assert_eq!(bytes.len() - 2, MAX_FRAME_LEN, "frame without delimiters");

        assert_events(&bytes, &frames(vec![worst_case()]));
    }

    // Bad frames

    #[test]
    fn a_corrupt_frame_is_rejected_and_the_next_one_decodes() {
        let mut bytes = encode_to_vec(&ClientDisplay::Loading);
        bytes[4] ^= 0x01; // a CRC byte, 0x28 to 0x29: still not a delimiter
        bytes.extend(encode_to_vec(&pelham()));

        assert_events(
            &bytes,
            &[
                Event::Rejected(DecodeError::IncorrectCrc),
                Event::Frame(pelham()),
            ],
        );
    }

    #[test]
    fn joining_mid_frame_rejects_the_partial_frame_and_syncs_on_the_next() {
        // The Pico boots, or the cable is plugged in, partway through a frame.
        let loading = encode_to_vec(&ClientDisplay::Loading);
        let mut bytes = loading[4..].to_vec();
        bytes.extend(stream(&[pelham(), ClientDisplay::Loading]));

        assert_events(
            &bytes,
            &[
                Event::Rejected(DecodeError::CobsDecode),
                Event::Frame(pelham()),
                Event::Frame(ClientDisplay::Loading),
            ],
        );
    }

    #[test]
    fn empty_frames_between_frames_are_skipped() {
        let mut bytes = vec![DELIMITER, DELIMITER];
        bytes.extend(encode_to_vec(&pelham()));
        bytes.extend([DELIMITER; 3]);
        bytes.extend(encode_to_vec(&ClientDisplay::Loading));
        bytes.push(DELIMITER);

        assert_events(&bytes, &frames(vec![pelham(), ClientDisplay::Loading]));
    }

    #[test]
    fn only_delimiters_report_nothing() {
        // An idle line.
        assert_events(&[DELIMITER; 10], &[]);
    }

    #[test]
    fn an_empty_frame_after_a_frame_split_across_feeds_is_skipped() {
        // The delimiter that ends a frame mustn't leave state that turns the
        // next delimiter into an error.
        let bytes = encode_to_vec(&pelham());
        let (body, delimiter) = bytes.split_at(bytes.len() - 1);
        let mut acc = Accumulator::new();

        let events = feed_chunks(&mut acc, [body, delimiter, &[DELIMITER], &[DELIMITER]]);

        assert_eq!(events, frames(vec![pelham()]));
    }

    #[test]
    fn arbitrary_bytes_never_panic_or_hang() {
        // feed_chunks would panic if feed stopped making progress.
        let mut state: u32 = 0x1234_5678;
        let bytes: Vec<u8> = (0..20_000)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // Mostly nonzero, so some runs get long enough to overflow.
                if state >> 28 == 0 {
                    0
                } else {
                    (state >> 16) as u8
                }
            })
            .collect();

        for size in CHUNK_SIZES {
            feed_in_chunks_of(&bytes, size);
        }
    }

    // Overflow

    #[test]
    fn an_oversized_frame_is_dropped_and_the_next_one_decodes() {
        let mut bytes = oversized();
        bytes.push(DELIMITER);
        bytes.extend(encode_to_vec(&pelham()));

        assert_events(&bytes, &[Event::Overflow, Event::Frame(pelham())]);
    }

    #[test]
    fn an_oversized_frame_is_dropped_up_to_its_delimiter() {
        // The tail of an oversized frame is a valid frame on its own. Starting
        // over when the buffer fills, instead of skipping to the delimiter,
        // would decode it. The offsets cover a restart that keeps the byte
        // that didn't fit and one that drops it.
        for extra in 0..3 {
            let mut bytes = vec![0x01; MAX_FRAME_LEN + extra];
            bytes.extend(without_leading_delimiter(&ClientDisplay::Loading));
            bytes.extend(encode_to_vec(&pelham()));

            assert_events(&bytes, &[Event::Overflow, Event::Frame(pelham())]);
        }
    }

    #[test]
    fn an_oversized_frame_many_times_the_buffer_is_reported_once() {
        let mut bytes = vec![0x01; 5 * MAX_FRAME_LEN + 3];
        bytes.extend(without_leading_delimiter(&ClientDisplay::Loading));
        bytes.extend(encode_to_vec(&pelham()));

        assert_events(&bytes, &[Event::Overflow, Event::Frame(pelham())]);
    }

    #[test]
    fn an_oversized_frame_ending_in_a_later_feed_is_dropped() {
        let mut acc = Accumulator::new();
        let mut events = feed_chunks(&mut acc, [&oversized()[..]]);
        let mut rest = vec![0x01; 10];
        rest.push(DELIMITER);
        rest.extend(encode_to_vec(&pelham()));
        events.extend(feed_chunks(&mut acc, [&rest[..]]));

        assert_eq!(events, [Event::Overflow, Event::Frame(pelham())]);
    }

    #[test]
    fn frames_keep_decoding_between_oversized_ones() {
        let mut bytes = Vec::new();
        for _ in 0..3 {
            bytes.extend(oversized());
            bytes.push(DELIMITER);
            bytes.extend(stream(&[pelham(), ClientDisplay::Loading]));
        }
        let expected: Vec<_> = (0..3)
            .flat_map(|_| {
                [
                    Event::Overflow,
                    Event::Frame(pelham()),
                    Event::Frame(ClientDisplay::Loading),
                ]
            })
            .collect();

        assert_events(&bytes, &expected);
    }

    #[test]
    fn an_oversized_frame_reports_only_the_overflow() {
        // Neither its delimiter nor an empty frame after it reports anything.
        let mut bytes = oversized();
        bytes.extend([DELIMITER, DELIMITER]);

        assert_events(&bytes, &[Event::Overflow]);
    }

    #[test]
    fn a_frame_one_byte_too_long_overflows_on_its_last_byte() {
        // The delimiter right after the byte that didn't fit ends the dropped
        // frame, so the next frame decodes straight away.
        let mut acc = Accumulator::new();
        let too_long = oversized();
        let (fits, extra) = too_long.split_at(MAX_FRAME_LEN);

        assert_eq!(feed_chunks(&mut acc, [fits]), []);
        assert_eq!(feed_chunks(&mut acc, [extra]), [Event::Overflow]);
        let mut rest = vec![DELIMITER];
        rest.extend(encode_to_vec(&pelham()));
        assert_eq!(feed_chunks(&mut acc, [&rest[..]]), frames(vec![pelham()]));
    }
}
