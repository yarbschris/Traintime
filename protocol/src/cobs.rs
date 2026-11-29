//! Consistent Overhead Byte Stuffing (COBS), used to frame packets on the
//! UART link.
//!
//! COBS rewrites a packet so it contains no `0x00` bytes, which frees `0x00`
//! to mark the end of each frame. A receiver that joins mid-stream, or loses
//! bytes, resyncs at the next `0x00` with no escaping or length prefix.
//!
//! The encoded packet is a sequence of blocks. Each block starts with a
//! *code byte* `n` (1 to 255), followed by `n - 1` data bytes, none of them
//! zero:
//!
//! - A code below `0xFF` means the block is followed by a zero in the
//!   original data, except for the last block, where that zero is the
//!   delimiter.
//! - A code of `0xFF` is a full block of 254 data bytes with no zero after it.
//!
//! ```text
//! data:     11 22 00 33
//! encoded:  03 11 22 02 33 00
//!           ^^       ^^    ^^ delimiter
//!           code bytes
//! ```
//!
//! Overhead is at least one code byte, at most one per 254 data bytes
//! (rounded up), plus the delimiter. [`cobs_encode`] writes the delimiter;
//! [`cobs_decode`] expects the receiver to have stripped it.

/// Marks the edges of frames on the wire. The COBS encoder removes this byte
/// from the data and the decoder puts it back.
///
/// COBS itself only needs one after each frame. The frame layer also sends one
/// before each frame, so noise picked up while the line was idle ends up in
/// its own frame, which receivers drop, instead of the front of the next.
///
/// Receivers should split on this constant, but it isn't configurable: code
/// bytes take every value from 1 to 255, so any other delimiter would collide
/// with them.
pub const DELIMITER: u8 = 0;
/// Bytes one [`DELIMITER`] takes on the wire.
pub const DELIMITER_LEN: usize = core::mem::size_of::<u8>();

/// The largest code byte: a full block with no zero after it.
const MAX_CODE: u8 = 0xFF;

/// Most data bytes one block can hold: `MAX_CODE` counts the code byte too.
const MAX_BLOCK_DATA_LEN: usize = MAX_CODE as usize - 1;

/// Worst-case length of [`cobs_encode`] output for `n` input bytes, including
/// the [`DELIMITER`].
///
/// That's the data, one code byte per started block of 254 bytes (at least
/// one, even for empty input), and the delimiter. Inputs with no zeros reach
/// it exactly.
pub const fn max_encoded_len(n: usize) -> usize {
    let code_bytes = if n == 0 {
        1
    } else {
        n.div_ceil(MAX_BLOCK_DATA_LEN)
    };
    n + code_bytes + DELIMITER_LEN
}

/// COBS-encodes `src` into `out`, including the trailing [`DELIMITER`].
///
/// Returns the encoded frame as a slice of the front of `out`, ready to send.
/// The output is at most [`max_encoded_len`]`(src.len())` bytes;
/// [`crate::frame`] sizes its buffers on this.
///
/// Returns `None` if `out` is too small. On `None`, `out` may have been
/// partly written.
pub fn cobs_encode<'a>(src: &[u8], out: &'a mut [u8]) -> Option<&'a [u8]> {
    // Start with a code byte
    let (mut code_index, mut write) = start_block(0);

    // Then, copy src into out, starting a new block at every delimiter byte
    // and after 254 consecutive data bytes
    for &byte in src {
        // 254 consecutive data bytes, finish block
        if write - code_index == usize::from(MAX_CODE) {
            (code_index, write) = finish_block(out, write, code_index)?;
        }

        if byte == DELIMITER {
            (code_index, write) = finish_block(out, write, code_index)?;
        } else {
            write = copy_byte(out, byte, write)?;
        }
    }
    // Finally, finish the last block, and append DELIMITER
    (code_index, _) = finish_block(out, write, code_index)?;
    let len = copy_byte(out, DELIMITER, code_index)?;

    out.get(..len)
}

/// Decodes one COBS frame in place.
///
/// `buf` holds the frame *without* its trailing [`DELIMITER`]. The decoded
/// data is written to the front of `buf` and returned as a slice of it.
/// Decoding in place is safe because the output is always shorter than the
/// input and is written behind the read position.
///
/// Returns `None` if the frame is corrupt: it is empty, has a zero code byte,
/// or has a code byte pointing past the end of `buf`. Zeros among the data
/// bytes are not checked for, because a receiver that splits on [`DELIMITER`]
/// cannot produce them. On `None`, the contents of `buf` are unspecified.
///
/// `Some` only means the blocks line up, not that the data is intact.
/// Checking that is the job of the frame's CRC.
pub fn cobs_decode(buf: &mut [u8]) -> Option<&[u8]> {
    // A valid encoding has at least one byte
    if buf.is_empty() {
        return None;
    }

    let mut read: usize = 0;
    let mut write: usize = 0;

    while read < buf.len() {
        let code = *buf.get(read)?;
        // Corrupt: Code byte cannot be the delimiter
        if code == DELIMITER {
            return None;
        }

        let block_len = usize::from(code);
        let next_code_byte_index = read + block_len;

        // Corrupt: Some bytes were dropped, code byte points past end
        if next_code_byte_index > buf.len() {
            return None;
        }

        buf.copy_within(read + 1..next_code_byte_index, write);
        read = next_code_byte_index;
        write += block_len - 1;

        // A code below 0xFF means that a zero followed this block, unless it was the last one
        if code != MAX_CODE && read < buf.len() {
            write = copy_byte(buf, DELIMITER, write)?;
        }
    }

    buf.get(..write)
}

/// Finishes the current block and starts a new one.
///
/// Sets the code byte at `code_index` to its distance from `write`, the index
/// just past the block, then reserves `write` for the next code byte.
///
/// Returns `(index of the new code byte, next free index)`, or `None` if
/// `code_index` is out of bounds or the distance doesn't fit in a `u8`. The
/// new indices are not bounds checked.
fn finish_block(out: &mut [u8], write: usize, code_index: usize) -> Option<(usize, usize)> {
    *out.get_mut(code_index)? = u8::try_from(write - code_index).ok()?;
    Some(start_block(write))
}

/// Reserves `index` for a code byte, without writing anything: the value
/// isn't known until [`finish_block`] fills it in.
///
/// Returns `(index, index + 1)`: where the code byte goes, and the next free
/// index. Always `Some`.
fn start_block(index: usize) -> (usize, usize) {
    (index, index + 1)
}

/// Writes `byte` at `index` and returns `index + 1`, or `None` if `index` is
/// out of bounds.
fn copy_byte(out: &mut [u8], byte: u8, index: usize) -> Option<usize> {
    *out.get_mut(index)? = byte;
    Some(index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::iter::once;

    /// Encodes into a buffer sized for the worst case and returns just the
    /// bytes that were written.
    fn encode(src: &[u8]) -> Vec<u8> {
        // Sized to exactly the worst case, so every encoder test also checks
        // that `max_encoded_len` is never too small.
        let mut out = vec![0u8; max_encoded_len(src.len())];
        cobs_encode(src, &mut out)
            .expect("buffer is sized for the worst case")
            .to_vec()
    }

    // After `empty_input`, the fixed-value tests up to
    // `zero_one_byte_before_a_full_block` are the 11 worked examples from the
    // Wikipedia COBS article, with the trailing 00 delimiter included.

    #[test]
    fn empty_input() {
        assert_eq!(encode(&[]), [0x01, 0x00]);
    }

    #[test]
    fn single_zero() {
        assert_eq!(encode(&[0x00]), [0x01, 0x01, 0x00]);
    }

    #[test]
    fn two_zeros() {
        assert_eq!(encode(&[0x00, 0x00]), [0x01, 0x01, 0x01, 0x00]);
    }

    #[test]
    fn zero_on_both_ends() {
        assert_eq!(encode(&[0x00, 0x11, 0x00]), [0x01, 0x02, 0x11, 0x01, 0x00]);
    }

    #[test]
    fn zero_in_the_middle() {
        assert_eq!(
            encode(&[0x11, 0x22, 0x00, 0x33]),
            [0x03, 0x11, 0x22, 0x02, 0x33, 0x00]
        );
    }

    #[test]
    fn no_zeros() {
        assert_eq!(
            encode(&[0x11, 0x22, 0x33, 0x44]),
            [0x05, 0x11, 0x22, 0x33, 0x44, 0x00]
        );
    }

    #[test]
    fn trailing_zeros() {
        assert_eq!(
            encode(&[0x11, 0x00, 0x00, 0x00]),
            [0x02, 0x11, 0x01, 0x01, 0x01, 0x00]
        );
    }

    #[test]
    fn exactly_254_non_zero_bytes_fill_one_block() {
        // A full block gets code 0xFF and no extra code byte after it.
        let src: Vec<u8> = (0x01..=0xFE).collect();
        let expected: Vec<u8> = once(0xFF).chain(0x01..=0xFE).chain(once(0x00)).collect();
        assert_eq!(encode(&src), expected);
    }

    #[test]
    fn leading_zero_then_254_non_zero_bytes() {
        let src: Vec<u8> = (0x00..=0xFE).collect();
        let expected: Vec<u8> = [0x01, 0xFF]
            .into_iter()
            .chain(0x01..=0xFE)
            .chain(once(0x00))
            .collect();
        assert_eq!(encode(&src), expected);
    }

    #[test]
    fn non_zero_run_of_255_spills_into_a_second_block() {
        let src: Vec<u8> = (0x01..=0xFF).collect();
        let expected: Vec<u8> = once(0xFF)
            .chain(0x01..=0xFE)
            .chain([0x02, 0xFF, 0x00])
            .collect();
        assert_eq!(encode(&src), expected);
    }

    #[test]
    fn zero_right_after_a_full_block() {
        // The zero after a 0xFF block is not implied, so it needs its own
        // code byte.
        let src: Vec<u8> = (0x02..=0xFF).chain(once(0x00)).collect();
        let expected: Vec<u8> = once(0xFF)
            .chain(0x02..=0xFF)
            .chain([0x01, 0x01, 0x00])
            .collect();
        assert_eq!(encode(&src), expected);
    }

    #[test]
    fn zero_one_byte_before_a_full_block() {
        let src: Vec<u8> = (0x03..=0xFF).chain([0x00, 0x01]).collect();
        let expected: Vec<u8> = once(0xFE)
            .chain(0x03..=0xFF)
            .chain([0x02, 0x01, 0x00])
            .collect();
        assert_eq!(encode(&src), expected);
    }

    #[test]
    fn only_zero_in_output_is_the_trailing_delimiter() {
        // Every byte value, four times over. The zeros are 256 apart, so each
        // 255-byte run between them crosses one block boundary.
        let src: Vec<u8> = (0..1024).map(|i| (i % 256) as u8).collect();
        let encoded = encode(&src);

        let (delimiter, body) = encoded.split_last().unwrap();
        assert_eq!(*delimiter, 0x00);
        assert!(
            !body.contains(&0x00),
            "found a zero before the delimiter at index {:?}",
            body.iter().position(|&b| b == 0x00)
        );
    }

    #[test]
    fn code_bytes_chain_lands_on_the_delimiter() {
        // Following each code byte forward by its value must walk exactly
        // onto the trailing 00, never past it.
        let src: Vec<u8> = (0..1024).map(|i| (i * 7 % 256) as u8).collect();
        let encoded = encode(&src);

        let mut i = 0;
        while encoded[i] != 0x00 {
            i += usize::from(encoded[i]);
            assert!(i < encoded.len(), "code byte chain ran off the end");
        }
        assert_eq!(i, encoded.len() - 1);
    }

    #[test]
    fn max_encoded_len_known_values() {
        assert_eq!(max_encoded_len(0), 2); // 01 00
        assert_eq!(max_encoded_len(1), 3);
        assert_eq!(max_encoded_len(254), 256); // one full block
        assert_eq!(max_encoded_len(255), 258); // spills into a second block
        assert_eq!(max_encoded_len(508), 511); // two full blocks
    }

    #[test]
    fn inputs_without_zeros_reach_max_encoded_len() {
        // With no zeros to replace, every block's code byte is pure overhead.
        // frame.rs sizes MAX_BYTES_ON_WIRE on this.
        for n in 0..=1024 {
            let src = vec![0x01; n];
            assert_eq!(
                encode(&src).len(),
                max_encoded_len(n),
                "wrong encoded length for {n} non-zero bytes"
            );
        }
    }

    #[test]
    fn exactly_sized_buffer_is_enough() {
        let src = [0x11, 0x22, 0x00, 0x33];
        let mut out = [0u8; 6];
        assert_eq!(
            cobs_encode(&src, &mut out),
            Some(&[0x03, 0x11, 0x22, 0x02, 0x33, 0x00][..])
        );
    }

    #[test]
    fn buffer_one_byte_short_returns_none() {
        let src = [0x11, 0x22, 0x00, 0x33];
        let mut out = [0u8; 5];
        assert_eq!(cobs_encode(&src, &mut out), None);
    }

    #[test]
    fn empty_buffer_returns_none() {
        assert_eq!(cobs_encode(&[], &mut []), None);
        assert_eq!(cobs_encode(&[0x11], &mut []), None);
    }

    #[test]
    fn buffer_too_small_for_block_overhead_returns_none() {
        // Fits the data plus delimiter, but not the second code byte.
        let src = [0x01; 255];
        let mut out = [0u8; 255 + 1 + 1];
        assert_eq!(cobs_encode(&src, &mut out), None);
    }

    #[test]
    fn bytes_past_the_returned_length_are_untouched() {
        let mut out = [0xAA; 16];
        let start = out.as_ptr();
        let encoded = cobs_encode(&[0x11, 0x00], &mut out).unwrap();
        assert_eq!(
            encoded.as_ptr(),
            start,
            "encoded slice must start at out[0]"
        );
        assert_eq!(encoded, [0x02, 0x11, 0x01, 0x00]);
        let len = encoded.len();
        assert!(out[len..].iter().all(|&b| b == 0xAA));
    }

    // ---- Decoding ----

    /// Decodes a copy of `frame` (no delimiter) and returns the decoded bytes.
    fn decode(frame: &[u8]) -> Option<Vec<u8>> {
        let mut buf = frame.to_vec();
        let decoded = cobs_decode(&mut buf)?.to_vec();
        Some(decoded)
    }

    /// Encodes `src`, strips the delimiter as the receiver would, decodes in
    /// place, and checks the original comes back.
    fn assert_round_trips(src: &[u8]) {
        let encoded = encode(src);
        let (_delimiter, frame) = encoded.split_last().unwrap();
        assert_eq!(
            decode(frame).as_deref(),
            Some(src),
            "round trip failed for {} input bytes",
            src.len()
        );
    }

    #[test]
    fn decodes_short_known_frames() {
        // Empty data, then the short Wikipedia examples, delimiter removed.
        let cases: &[(&[u8], &[u8])] = &[
            (&[0x01], &[]),
            (&[0x01, 0x01], &[0x00]),
            (&[0x01, 0x01, 0x01], &[0x00, 0x00]),
            (&[0x01, 0x02, 0x11, 0x01], &[0x00, 0x11, 0x00]),
            (&[0x03, 0x11, 0x22, 0x02, 0x33], &[0x11, 0x22, 0x00, 0x33]),
            (&[0x05, 0x11, 0x22, 0x33, 0x44], &[0x11, 0x22, 0x33, 0x44]),
            (&[0x02, 0x11, 0x01, 0x01, 0x01], &[0x11, 0x00, 0x00, 0x00]),
        ];
        for (frame, expected) in cases {
            assert_eq!(
                decode(frame).as_deref(),
                Some(*expected),
                "frame {frame:02X?}"
            );
        }
    }

    #[test]
    fn full_last_block_has_no_trailing_zero() {
        // 0xFF block that is also the last block: neither condition implies a zero.
        let frame: Vec<u8> = once(0xFF).chain(0x01..=0xFE).collect();
        let expected: Vec<u8> = (0x01..=0xFE).collect();
        assert_eq!(decode(&frame), Some(expected));
    }

    #[test]
    fn full_block_in_the_middle_has_no_implied_zero() {
        let frame: Vec<u8> = once(0xFF).chain(0x01..=0xFE).chain([0x02, 0xFF]).collect();
        let expected: Vec<u8> = (0x01..=0xFF).collect();
        assert_eq!(decode(&frame), Some(expected));
    }

    #[test]
    fn zero_after_a_full_block_is_decoded() {
        let frame: Vec<u8> = once(0xFF).chain(0x02..=0xFF).chain([0x01, 0x01]).collect();
        let expected: Vec<u8> = (0x02..=0xFF).chain(once(0x00)).collect();
        assert_eq!(decode(&frame), Some(expected));
    }

    #[test]
    fn round_trips_every_encoder_example() {
        assert_round_trips(&[]);
        assert_round_trips(&[0x00]);
        assert_round_trips(&[0x00, 0x00]);
        assert_round_trips(&[0x00, 0x11, 0x00]);
        assert_round_trips(&[0x11, 0x22, 0x00, 0x33]);
        assert_round_trips(&[0x11, 0x22, 0x33, 0x44]);
        assert_round_trips(&[0x11, 0x00, 0x00, 0x00]);
        assert_round_trips(&(0x01..=0xFE).collect::<Vec<u8>>());
        assert_round_trips(&(0x00..=0xFE).collect::<Vec<u8>>());
        assert_round_trips(&(0x01..=0xFF).collect::<Vec<u8>>());
        assert_round_trips(&(0x02..=0xFF).chain(once(0x00)).collect::<Vec<u8>>());
        assert_round_trips(&(0x03..=0xFF).chain([0x00, 0x01]).collect::<Vec<u8>>());
    }

    #[test]
    fn round_trips_non_zero_runs_of_every_length() {
        // Hits every position relative to the 254-byte block boundary.
        for n in 0..=1024 {
            assert_round_trips(&vec![0x01; n]);
        }
    }

    #[test]
    fn round_trips_zero_runs_of_every_length() {
        for n in 0..=600 {
            assert_round_trips(&vec![0x00; n]);
        }
    }

    #[test]
    fn round_trips_mixed_data() {
        // Deterministic pseudo-random bytes with roughly 1 in 8 zeros. Gives
        // many short blocks of varying size, never a full one.
        let mut state: u32 = 0x1234_5678;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        for len in [1, 2, 253, 254, 255, 256, 508, 509, 1000, 2048] {
            let src: Vec<u8> = (0..len)
                .map(|_| {
                    let b = next();
                    if b < 32 { 0x00 } else { b }
                })
                .collect();
            assert_round_trips(&src);
        }
        // 599-byte runs without zeros: two full blocks, then a partial one.
        let src: Vec<u8> = (0..2048u32)
            .map(|i| if i % 600 == 0 { 0 } else { 0xAB })
            .collect();
        assert_round_trips(&src);
    }

    #[test]
    fn decoded_data_is_at_the_front_of_the_buffer() {
        let mut buf = [0x03, 0x11, 0x22, 0x02, 0x33];
        let start = buf.as_ptr();
        let decoded = cobs_decode(&mut buf).unwrap();
        assert_eq!(
            decoded.as_ptr(),
            start,
            "decoded slice must start at buf[0]"
        );
        assert_eq!(decoded, [0x11, 0x22, 0x00, 0x33]);
    }

    #[test]
    fn empty_frame_is_corrupt() {
        // Every valid encoding has at least one code byte, so an empty frame
        // (two delimiters back to back on the wire) can't be valid.
        assert_eq!(cobs_decode(&mut []), None);
    }

    #[test]
    fn zero_code_byte_is_corrupt() {
        assert_eq!(decode(&[0x00]), None);
        assert_eq!(decode(&[0x00, 0x11, 0x22]), None);
    }

    #[test]
    fn zero_code_byte_after_the_first_block_is_corrupt() {
        assert_eq!(decode(&[0x02, 0x11, 0x00, 0x33]), None);
    }

    #[test]
    fn code_byte_overrunning_the_frame_is_corrupt() {
        assert_eq!(decode(&[0x05, 0x11, 0x22]), None);
        assert_eq!(decode(&[0xFF]), None);
    }

    #[test]
    fn later_code_byte_overrunning_the_frame_is_corrupt() {
        // First block is fine; the second claims more bytes than remain.
        assert_eq!(decode(&[0x02, 0x11, 0x04, 0x22]), None);
    }

    #[test]
    fn truncated_frame_is_corrupt() {
        // A frame that lost its tail on the wire, e.g. dropped UART bytes.
        let encoded = encode(&(0x01..=0xFF).collect::<Vec<u8>>());
        let frame = &encoded[..encoded.len() - 1];
        for cut in 1..frame.len() {
            // Only cuts inside a block are detectable; a cut exactly at a
            // block boundary is a valid shorter frame and is the CRC's job.
            if cut == 255 {
                continue;
            }
            assert_eq!(decode(&frame[..cut]), None, "cut at {cut} not detected");
        }
    }
}
