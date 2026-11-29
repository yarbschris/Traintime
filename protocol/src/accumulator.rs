use core::default;

use crate::{DELIMITER, MAX_FRAME_LEN, client_display::ClientDisplay, frame};
use postcard::accumulator::FeedResult;

pub struct Accumulator {
    buf: [u8; MAX_FRAME_LEN],
    len: usize,
    overflowed: bool,
}

impl Accumulator {
    pub fn new() -> Self {
        Accumulator {
            buf: [0u8; MAX_FRAME_LEN],
            len: 0,
            overflowed: false,
        }
    }

    pub fn feed<'a>(&mut self, buf: &'a [u8]) -> FeedResult<'a, ClientDisplay> {
        for (i, &byte) in buf.iter().enumerate() {
            if byte == DELIMITER {
                if self.overflowed {
                    self.overflowed = false;
                    self.len = 0;
                    continue;
                }
                match frame::decode(&mut self.buf[..self.len]) {
                    Ok(client_display) => {
                        self.len = 0;
                        return FeedResult::Success {
                            data: client_display,
                            remaining: &buf[i + 1..],
                        };
                    }
                    Err(_) => {
                        self.len = 0;
                        return FeedResult::DeserError(&buf[i + 1..]);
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
                    return FeedResult::OverFull(&buf[i + 1..]);
                }
            }
        }
        FeedResult::Consumed
    }
}

impl default::Default for Accumulator {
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
    enum Event {
        Frame(ClientDisplay),
        Rejected,
        Overflow,
    }

    /// Chunk sizes every stream is fed in: one byte at a time, odd sizes that
    /// split frames in different places, sizes around a full frame, and the
    /// whole stream at once.
    const CHUNK_SIZES: [usize; 10] = [1, 2, 3, 7, 64, 255, 673, 674, 675, usize::MAX];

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
                    FeedResult::DeserError(remaining) => (Event::Rejected, remaining),
                    FeedResult::OverFull(remaining) => (Event::Overflow, remaining),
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

    /// Like `assert_events`, but only checks the frames, for streams where
    /// whether an error gets reported isn't decided yet.
    fn assert_frames(bytes: &[u8], expected: &[ClientDisplay]) {
        for size in CHUNK_SIZES {
            let frames: Vec<_> = feed_in_chunks_of(bytes, size)
                .into_iter()
                .filter_map(|event| match event {
                    Event::Frame(display) => Some(display),
                    _ => None,
                })
                .collect();
            assert_eq!(frames, expected, "chunks of {size}");
        }
    }

    fn frames(events: Vec<ClientDisplay>) -> Vec<Event> {
        events.into_iter().map(Event::Frame).collect()
    }

    fn encode_to_vec(display: &ClientDisplay) -> Vec<u8> {
        let mut out = [0u8; MAX_BYTES_ON_WIRE];
        frame::encode(display, &mut out).unwrap().to_vec()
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
        assert_eq!(bytes.len() - 1, MAX_FRAME_LEN);

        assert_events(&bytes, &frames(vec![worst_case()]));
    }

    // Bad frames

    #[test]
    fn a_corrupt_frame_is_rejected_and_the_next_one_decodes() {
        let mut bytes = encode_to_vec(&ClientDisplay::Loading);
        bytes[3] ^= 0x01; // a CRC byte, 0x28 to 0x29: still not a delimiter
        bytes.extend(encode_to_vec(&pelham()));

        assert_events(&bytes, &[Event::Rejected, Event::Frame(pelham())]);
    }

    #[test]
    fn joining_mid_frame_rejects_the_partial_frame_and_syncs_on_the_next() {
        // The Pico boots, or the cable is plugged in, partway through a frame.
        let loading = encode_to_vec(&ClientDisplay::Loading);
        let mut bytes = loading[3..].to_vec();
        bytes.extend(stream(&[pelham(), ClientDisplay::Loading]));

        assert_events(
            &bytes,
            &[
                Event::Rejected,
                Event::Frame(pelham()),
                Event::Frame(ClientDisplay::Loading),
            ],
        );
    }

    #[test]
    fn empty_frames_between_frames_never_become_frames() {
        let mut bytes = vec![DELIMITER, DELIMITER];
        bytes.extend(encode_to_vec(&pelham()));
        bytes.extend([DELIMITER; 3]);
        bytes.extend(encode_to_vec(&ClientDisplay::Loading));
        bytes.push(DELIMITER);

        assert_frames(&bytes, &[pelham(), ClientDisplay::Loading]);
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

        assert_frames(&bytes, &[pelham()]);
    }

    #[test]
    fn an_oversized_frame_is_dropped_up_to_its_delimiter() {
        // The tail of an oversized frame is a valid frame on its own. Starting
        // over when the buffer fills, instead of skipping to the delimiter,
        // would decode it. The offsets cover a restart that keeps the byte
        // that didn't fit and one that drops it.
        for extra in 0..3 {
            let mut bytes = vec![0x01; MAX_FRAME_LEN + extra];
            bytes.extend(encode_to_vec(&ClientDisplay::Loading));
            bytes.extend(encode_to_vec(&pelham()));

            assert_frames(&bytes, &[pelham()]);
        }
    }

    #[test]
    fn an_oversized_frame_many_times_the_buffer_is_dropped() {
        let mut bytes = vec![0x01; 5 * MAX_FRAME_LEN + 3];
        bytes.extend(encode_to_vec(&ClientDisplay::Loading));
        bytes.extend(encode_to_vec(&pelham()));

        assert_frames(&bytes, &[pelham()]);
    }

    #[test]
    fn an_oversized_frame_ending_in_a_later_feed_is_dropped() {
        let mut acc = Accumulator::new();
        let mut events = feed_chunks(&mut acc, [&oversized()[..]]);
        let mut rest = vec![0x01; 10];
        rest.push(DELIMITER);
        rest.extend(encode_to_vec(&pelham()));
        events.extend(feed_chunks(&mut acc, [&rest[..]]));

        let frames: Vec<_> = events
            .iter()
            .filter(|event| matches!(event, Event::Frame(_)))
            .collect();
        assert_eq!(frames, [&Event::Frame(pelham())]);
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
            .flat_map(|_| [pelham(), ClientDisplay::Loading])
            .collect();

        assert_frames(&bytes, &expected);
    }

    #[test]
    fn an_oversized_frame_never_reports_more_frames_than_were_sent() {
        let mut bytes = oversized();
        bytes.push(DELIMITER);

        assert_frames(&bytes, &[]);
    }
}
