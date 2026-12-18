//! Frames: how a [`ClientDisplay`] travels over the UART link.
//!
//! A frame is built in three layers:
//!
//! ```text
//! unencoded:  [version: 1 byte][postcard(ClientDisplay)][CRC-32: 4 bytes, little-endian]
//! frame:      COBS(unencoded)
//! on wire:    00, frame, 00
//! ```
//!
//! - **Version:** [`VERSION_BYTE`], so a receiver can drop frames in a format
//!   it doesn't know.
//! - **Payload:** the display, serialized with `postcard`.
//! - **CRC:** CRC-32/ISO-HDLC over the version and the payload. Covering the
//!   version means a damaged version byte reads as corruption, not as a newer
//!   sender.
//! - **COBS:** removes every `00` from the bytes above, so the
//!   [`DELIMITER`] marks the edges of frames and nothing
//!   else.
//! - **Delimiters:** one after the frame, and one before it. The leading one
//!   flushes any noise the line picked up while idle, which would otherwise
//!   join the front of the frame and ruin it. To a receiver it ends an empty
//!   frame, which it skips.
//!
//! For example, [`ClientDisplay::WaitingForSelection`] (variant `00`):
//!
//! ```text
//! unencoded:     02 00 7D 70 EF 73
//!                ^^ ^^ ^^^^^^^^^^^ CRC 0x73EF707D
//!                |  payload
//!                version
//! on wire: 00 02 02 05 7D 70 EF 73 00
//!          ^^ ^^    ^^             ^^ trailing delimiter
//!          |  COBS code bytes
//!          leading delimiter
//! ```
//!
//! A receiver collects the bytes between two delimiters, then [`decode`] undoes the
//! layers in reverse: COBS, CRC check, version check, `postcard`. A frame that
//! fails any step is dropped whole. Nothing is resent, because every frame is the whole
//! screen: the next good one replaces whatever was lost.
//!
//! The largest frame is [`MAX_BYTES_ON_WIRE`] bytes, 58.7 ms at 115200 baud.

use crate::{
    DELIMITER,
    client_display::{CLIENT_DISPLAY_MAX_ENCODED_LEN, ClientDisplay},
    cobs::{DELIMITER_LEN, cobs_decode, cobs_encode, max_encoded_len},
    crc::{CRC_LEN, crc32},
};

const VERSION_LEN: usize = 1;

const UNENCODED_MAX_LEN: usize = VERSION_LEN + CLIENT_DISPLAY_MAX_ENCODED_LEN + CRC_LEN;
/// The most bytes one frame takes on the wire: a frame of [`MAX_FRAME_LEN`]
/// bytes with a [`DELIMITER`] on each side. [`encode`]'s output buffer is this
/// size.
pub const MAX_BYTES_ON_WIRE: usize = DELIMITER_LEN + max_encoded_len(UNENCODED_MAX_LEN);
/// The longest a frame can be between its two delimiters: COBS-encoded
/// `[version][ClientDisplay][CRC]`, without either [`DELIMITER`]. A receiver
/// needs a buffer this size; anything longer can't be a valid frame.
pub const MAX_FRAME_LEN: usize = MAX_BYTES_ON_WIRE - (2 * DELIMITER_LEN);
/// First byte of a frame before COBS, encodes the frame version. Frames with unrecognized version
/// are dropped. Bumped on breaking changes.
pub const VERSION_BYTE: u8 = 2;

const BAUD_RATE: usize = 115_200;
// 8N1: a start bit, 8 data bits and a stop bit
const WIRE_BITS_PER_BYTE: usize = 10;
const MAX_FRAME_TIME_MS: usize = 100;
// bits * 1000 / baud <= ms, rearranged so nothing is rounded away
const _: () = assert!(
    MAX_BYTES_ON_WIRE * WIRE_BITS_PER_BYTE * 1000 <= MAX_FRAME_TIME_MS * BAUD_RATE,
    "a worst-case frame takes too long to send"
);

/// Encodes `client_display` as one frame, ready to send.
///
/// Returns the bytes to put on the wire: a slice of the front of `out` that
/// starts and ends with the [`DELIMITER`]. See the [module docs](self) for
/// the layout.
///
/// `out` is sized for the largest possible frame, so any display fits. Its
/// previous contents don't matter, so one buffer can be reused for every
/// frame; bytes after the returned slice are left over and must not be sent.
///
/// # Errors
///
/// [`EncodeError::IncorrectConstants`] if an internal buffer or `out` is too
/// small. No display can cause this: it means this crate's size constants are
/// wrong, which the worst-case tests guard against. The contents of `out` are
/// then unspecified.
///
/// # Examples
///
/// ```
/// use protocol::client_display::ClientDisplay;
/// use protocol::frame::{self, MAX_BYTES_ON_WIRE};
///
/// let mut out = [0u8; MAX_BYTES_ON_WIRE];
/// let on_wire = frame::encode(&ClientDisplay::WaitingForSelection, &mut out)?;
///
/// assert_eq!(on_wire, [0x00, 0x02, 0x02, 0x05, 0x7D, 0x70, 0xEF, 0x73, 0x00]);
/// # Ok::<(), frame::EncodeError>(())
/// ```
pub fn encode<'a>(
    client_display: &ClientDisplay,
    out: &'a mut [u8; MAX_BYTES_ON_WIRE],
) -> Result<&'a [u8], EncodeError> {
    // Scratch buffer. COBS cannot encode inplace, so this buffer is used
    // to build the payload pre-COBS
    let mut scratch: [u8; UNENCODED_MAX_LEN] = [0u8; UNENCODED_MAX_LEN];
    // Running written length of scratch buffer
    let mut filled: usize = 0;

    // Write version byte
    scratch[filled] = VERSION_BYTE;
    filled += VERSION_LEN;

    // Write serialized `client_display` to scratch buffer, take the len() of returned slice,
    // dropping the mutable reference to the slice in the process
    // Then increase `filled` by the `client_display_len`
    let client_display_len = postcard::to_slice(
        client_display,
        scratch
            .get_mut(filled..)
            .ok_or(EncodeError::IncorrectConstants)?,
    )
    .map_err(|_| EncodeError::IncorrectConstants)?
    .len();
    filled += client_display_len;

    // Calculate crc of buffer to `filled` and save as little endian bytes
    let crc_bytes = crc32(&scratch[..filled]).to_le_bytes();
    // Write CRC bytes to scratch and increase `filled` by `CRC_LEN`
    scratch
        .get_mut(filled..filled + CRC_LEN)
        .ok_or(EncodeError::IncorrectConstants)?
        .copy_from_slice(&crc_bytes);
    filled += CRC_LEN;

    let (delimiter, rest) = out
        .split_first_mut()
        .ok_or(EncodeError::IncorrectConstants)?;

    *delimiter = DELIMITER;

    // COBS encode should never fail when UNENCODED_MAX_LEN and MAX_BYTES_ON_WIRE are calculated correctly
    let encoded_len = cobs_encode(&scratch[..filled], rest)
        .ok_or(EncodeError::IncorrectConstants)?
        .len();

    out.get(..encoded_len + DELIMITER_LEN)
        .ok_or(EncodeError::IncorrectConstants)
}

/// Decodes one frame back into the [`ClientDisplay`] it carries.
///
/// `buf` holds one frame *without* its [`DELIMITER`]: the
/// bytes between two delimiters on the wire. Decoding happens in place, so
/// `buf` is overwritten and its contents afterwards are unspecified, whether
/// or not decoding succeeds. The returned display owns its data, so the
/// buffer can be reused for the next frame straight away.
///
/// The checks run in a fixed order, and the first to fail decides the error:
/// COBS, length, CRC, version, payload, then leftover bytes. The CRC comes
/// before the version, so a damaged version byte reads as
/// [`IncorrectCrc`](DecodeError::IncorrectCrc), not as a different version.
///
/// # Errors
///
/// Any [`DecodeError`]. Whatever the error, the frame should be dropped: the
/// next good frame replaces it.
///
/// # Examples
///
/// ```
/// use protocol::client_display::ClientDisplay;
/// use protocol::frame;
///
/// // WaitingForSelection, as on the wire, with the delimiter stripped
/// let mut buf = [0x02, 0x02, 0x05, 0x7D, 0x70, 0xEF, 0x73];
///
/// assert_eq!(frame::decode(&mut buf), Ok(ClientDisplay::WaitingForSelection));
/// ```
pub fn decode(buf: &mut [u8]) -> Result<ClientDisplay, DecodeError> {
    let decoded = cobs_decode(buf).ok_or(DecodeError::CobsDecode)?;

    let len = decoded.len();
    if len < VERSION_LEN + CRC_LEN {
        return Err(DecodeError::FrameTooShort);
    }

    let (checked, &crc_bytes) = decoded
        .split_last_chunk::<CRC_LEN>()
        .ok_or(DecodeError::FrameTooShort)?;

    if crc32(checked) != u32::from_le_bytes(crc_bytes) {
        return Err(DecodeError::IncorrectCrc);
    }

    let (&version, client_display) = checked.split_first().ok_or(DecodeError::FrameTooShort)?;

    if version != VERSION_BYTE {
        return Err(DecodeError::IncorrectVersion(version));
    }

    let (client_display, excess_bytes) = postcard::take_from_bytes::<ClientDisplay>(client_display)
        .map_err(|_| DecodeError::MalformedFrame)?;

    if !excess_bytes.is_empty() {
        return Err(DecodeError::TrailingBytes);
    }

    Ok(client_display)
}

/// Why a frame couldn't be encoded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    /// This error will only occur when an incorrectly defined constant, such as
    /// [`MAX_BYTES_ON_WIRE`], `UNENCODED_MAX_LEN`, [`MAX_FRAME_LEN`], `VERSION_LEN`,
    /// or `CRC_LEN`, causes the frame encoder to fail because a frame buffer is too small
    IncorrectConstants,
}

impl core::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            EncodeError::IncorrectConstants => {
                write!(
                    f,
                    "a frame buffer was too small: the frame size constants are wrong"
                )
            }
        }
    }
}
impl core::error::Error for EncodeError {}

/// Why a frame couldn't be decoded.
///
/// Only [`IncorrectVersion`](DecodeError::IncorrectVersion) points to
/// something to fix. The others mean the frame was damaged on the way (or, for
/// [`MalformedFrame`](DecodeError::MalformedFrame) and
/// [`TrailingBytes`](DecodeError::TrailingBytes), possibly a sender with a
/// mismatched format that didn't bump the version), and the next frame
/// usually decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// The frame's CRC is valid, but its version isn't [`VERSION_BYTE`]: the
    /// sender uses another format, so the server or the firmware needs
    /// updating. Holds the version that was received.
    IncorrectVersion(u8),
    /// The bytes aren't valid COBS: a zero code byte, a code byte pointing
    /// past the end of the frame, or an empty frame. Usually bytes were lost
    /// on the wire.
    CobsDecode,
    /// The CRC doesn't match the version and payload: the frame was damaged.
    IncorrectCrc,
    /// The version is right, but the payload isn't a valid [`ClientDisplay`]:
    /// for example, an unknown variant or more than
    /// [`MAX_ARRIVALS`](crate::client_display::MAX_ARRIVALS) arrivals.
    MalformedFrame,
    /// After COBS, the frame is too short to hold a version byte and a CRC.
    FrameTooShort,
    /// The payload decoded, but bytes were left over after it.
    TrailingBytes,
}

impl core::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DecodeError::IncorrectVersion(version) => {
                write!(
                    f,
                    "version byte ({version}) does not match, check for firmware update"
                )
            }
            DecodeError::CobsDecode => {
                write!(f, "could not decode cobs frame")
            }
            DecodeError::IncorrectCrc => {
                write!(f, "malformed frame: crc incorrect")
            }
            DecodeError::MalformedFrame => write!(f, "payload is not a valid `ClientDisplay`"),
            DecodeError::FrameTooShort => write!(f, "malformed frame: too few bytes"),
            DecodeError::TrailingBytes => write!(f, "malformed frame: leftover bytes"),
        }
    }
}
impl core::error::Error for DecodeError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DELIMITER,
        arrival::{Arrival, MAX_HEADSIGN_LEN, MAX_ROUTE_ID_LEN},
        client_display::{ArrivalList, MAX_ARRIVALS},
        cobs::cobs_decode,
    };

    fn encode_to_vec(display: &ClientDisplay) -> Vec<u8> {
        let mut out = [0u8; MAX_BYTES_ON_WIRE];
        encode(display, &mut out).unwrap().to_vec()
    }

    fn arrivals(arrivals: &[Arrival]) -> ClientDisplay {
        ClientDisplay::Arrivals(ArrivalList::soonest(arrivals.iter().cloned()))
    }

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
            arrivals(&[
                Arrival::new("6", "Pelham Bay Park", 4, Some(-90)).unwrap(),
                Arrival::new("GS", "Grand Central-42 St", 0, None).unwrap(),
            ]),
            worst_case(),
        ]
    }

    // The CRCs in the golden frames come from Python, over the version byte
    // and the payload: hex(zlib.crc32(bytes([0x02, 0x00]))) == 0x73ef707d.
    // If one of these fails, the wire format changed: bump the version.
    // The version is a literal, not `VERSION_BYTE`, so these pin the bytes on
    // the wire and a bump has to update them by hand, CRCs included.

    #[test]
    fn waiting_for_selection_encodes_to_known_bytes() {
        #[rustfmt::skip]
        let expected = [
            0x00,                   // leading delimiter
            0x02,                   // code byte
            0x02,                   // version
            0x05,                   // code byte, standing in for variant 0x00
            0x7D, 0x70, 0xEF, 0x73, // CRC 0x73EF707D, little-endian
            0x00,                   // delimiter
        ];

        assert_eq!(encode_to_vec(&ClientDisplay::WaitingForSelection), expected);
    }

    #[test]
    fn loading_encodes_to_known_bytes() {
        #[rustfmt::skip]
        let expected = [
            0x00,                   // leading delimiter
            0x07,                   // code byte
            0x02,                   // version
            0x01,                   // variant: Loading
            0xEB, 0x40, 0xE8, 0x04, // CRC 0x04E840EB, little-endian
            0x00,                   // delimiter
        ];

        assert_eq!(encode_to_vec(&ClientDisplay::Loading), expected);
    }

    #[test]
    fn arrivals_encode_to_known_bytes() {
        // The last two payload bytes are zero, so the payload is stuffed too.
        let display = arrivals(&[Arrival::new("GS", "Grand Central-42 St", 0, None).unwrap()]);

        #[rustfmt::skip]
        let expected = [
            0x00,                   // leading delimiter
            0x1B,                   // code byte
            0x02,                   // version
            0x04,                   // variant: Arrivals
            0x01,                   // list length: 1
            0x02, b'G', b'S',       // route_id: len 2
            0x13,                   // headsign: len 19
            b'G', b'r', b'a', b'n', b'd', b' ',
            b'C', b'e', b'n', b't', b'r', b'a', b'l', b'-', b'4', b'2', b' ',
            b'S', b't',
            0x01,                   // code byte, standing in for seconds 0
            0x05,                   // code byte, standing in for delay None
            0x8F, 0xB2, 0x96, 0xB3, // CRC 0xB396B28F, little-endian
            0x00,                   // delimiter
        ];

        assert_eq!(encode_to_vec(&display), expected);
    }

    #[test]
    fn zero_byte_in_the_crc_is_stuffed() {
        // Chosen because its CRC, 0x004C7A06, has a zero byte, which lands
        // last. A CRC appended after COBS would put a stray 00 on the wire.
        // 1062 s is over 127, so this also pins a two-byte varint.
        let display = arrivals(&[Arrival::new("6", "Pelham Bay Park", 1062, None).unwrap()]);

        #[rustfmt::skip]
        let expected = [
            0x00,                   // leading delimiter
            0x18,                   // code byte
            0x02,                   // version
            0x04,                   // variant: Arrivals
            0x01,                   // list length: 1
            0x01, b'6',             // route_id: len 1
            0x0F,                   // headsign: len 15
            b'P', b'e', b'l', b'h', b'a', b'm', b' ',
            b'B', b'a', b'y', b' ',
            b'P', b'a', b'r', b'k',
            0xA6, 0x08,             // seconds: 1062, varint
            0x04,                   // code byte, standing in for delay None
            0x06, 0x7A, 0x4C,       // CRC 0x004C7A06, little-endian, first 3 bytes
            0x01,                   // code byte, standing in for the CRC's 0x00
            0x00,                   // delimiter
        ];

        assert_eq!(encode_to_vec(&display), expected);
    }

    #[test]
    fn worst_case_display_encodes_to_exactly_max_bytes_on_wire() {
        // Equality, not <=: an overestimate is a wrong number too.
        assert_eq!(encode_to_vec(&worst_case()).len(), MAX_BYTES_ON_WIRE);
    }

    #[test]
    fn size_constants_have_their_documented_values() {
        // Receivers size their buffers on these, so a change should be
        // deliberate.
        assert_eq!(MAX_FRAME_LEN, 674);
        assert_eq!(MAX_BYTES_ON_WIRE, 676);
    }

    #[test]
    fn every_frame_is_version_payload_crc_under_cobs_between_delimiters() {
        for display in displays() {
            let mut frame = encode_to_vec(&display);
            assert_eq!(frame.first(), Some(&DELIMITER), "{display:?}");
            frame.remove(0);
            assert_eq!(frame.pop(), Some(DELIMITER), "{display:?}");
            assert!(!frame.contains(&DELIMITER), "{display:?}");

            let unencoded = cobs_decode(&mut frame).unwrap();
            let (checked, crc) = unencoded.split_last_chunk::<CRC_LEN>().unwrap();
            let (version, payload) = checked.split_first().unwrap();

            assert_eq!(u32::from_le_bytes(*crc), crc32(checked), "{display:?}");
            assert_eq!(*version, VERSION_BYTE);
            assert_eq!(postcard::from_bytes(payload), Ok(display));
        }
    }

    #[test]
    fn leftover_bytes_in_the_buffer_do_not_change_the_frame() {
        // The sender reuses one buffer, so a short frame follows a long one.
        let mut out = [0u8; MAX_BYTES_ON_WIRE];
        encode(&worst_case(), &mut out).unwrap();

        for display in displays() {
            assert_eq!(
                encode(&display, &mut out).unwrap(),
                encode_to_vec(&display),
                "{display:?}"
            );
        }
    }

    // ---- Decoding ----

    /// Decodes a copy of `frame` (no delimiter), because `decode` overwrites
    /// its input.
    fn decode_copy(frame: &[u8]) -> Result<ClientDisplay, DecodeError> {
        let mut buf = frame.to_vec();
        decode(&mut buf)
    }

    /// COBS-encodes `unencoded` as it is and strips the delimiter, as the
    /// receiver would.
    fn cobs_frame(unencoded: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; max_encoded_len(unencoded.len())];
        let on_wire = cobs_encode(unencoded, &mut out).unwrap();
        on_wire.strip_suffix(&[DELIMITER]).unwrap().to_vec()
    }

    /// `version_and_payload` followed by its correct CRC, before COBS.
    fn with_valid_crc(version_and_payload: &[u8]) -> Vec<u8> {
        let crc = crc32(version_and_payload).to_le_bytes();
        [version_and_payload, &crc].concat()
    }

    /// A frame whose CRC is correct whatever `version_and_payload` holds, for
    /// reaching the checks that come after the CRC.
    fn frame_with_valid_crc(version_and_payload: &[u8]) -> Vec<u8> {
        cobs_frame(&with_valid_crc(version_and_payload))
    }

    /// `display`'s frame with both delimiters stripped, as the receiver
    /// hands it to `decode`.
    fn encoded_frame(display: &ClientDisplay) -> Vec<u8> {
        let on_wire = encode_to_vec(display);
        on_wire
            .strip_prefix(&[DELIMITER])
            .and_then(|frame| frame.strip_suffix(&[DELIMITER]))
            .unwrap()
            .to_vec()
    }

    #[test]
    fn decodes_known_bytes() {
        // Same golden frames as the encode tests, without the delimiters, so
        // decode is checked against fixed bytes and not only against encode.
        assert_eq!(
            decode_copy(&[0x02, 0x02, 0x05, 0x7D, 0x70, 0xEF, 0x73]),
            Ok(ClientDisplay::WaitingForSelection)
        );
        assert_eq!(
            decode_copy(&[0x07, 0x02, 0x01, 0xEB, 0x40, 0xE8, 0x04]),
            Ok(ClientDisplay::Loading)
        );
    }

    #[test]
    fn decodes_a_crc_with_a_zero_byte() {
        // CRC 0x004C7A06, see `zero_byte_in_the_crc_is_stuffed`.
        let display = arrivals(&[Arrival::new("6", "Pelham Bay Park", 1062, None).unwrap()]);

        assert_eq!(decode_copy(&encoded_frame(&display)), Ok(display));
    }

    #[test]
    fn every_display_round_trips() {
        for display in displays() {
            assert_eq!(decode_copy(&encoded_frame(&display)), Ok(display));
        }
    }

    #[test]
    fn delimiter_must_already_be_stripped() {
        let on_wire = encode_to_vec(&ClientDisplay::Loading);

        assert_eq!(decode_copy(&on_wire), Err(DecodeError::CobsDecode));
    }

    #[test]
    fn invalid_cobs_is_rejected() {
        // The code byte points past the end of the frame.
        assert_eq!(
            decode_copy(&[0x07, 0x01, 0x01]),
            Err(DecodeError::CobsDecode)
        );
    }

    #[test]
    fn empty_frame_is_rejected() {
        // Two delimiters in a row on the wire.
        assert_eq!(decode_copy(&[]), Err(DecodeError::CobsDecode));
    }

    #[test]
    fn frame_too_short_for_a_version_and_crc_is_rejected() {
        // At 4 bytes the CRC is wrong too, so this also pins that the length
        // is checked first.
        for len in 0..VERSION_LEN + CRC_LEN {
            let frame = cobs_frame(&vec![0x01; len]);

            assert_eq!(
                decode_copy(&frame),
                Err(DecodeError::FrameTooShort),
                "{len} bytes after COBS"
            );
        }
    }

    #[test]
    fn crc_with_no_version_is_rejected() {
        // The CRC of nothing is 0, so four zero bytes pass the CRC check and
        // leave no version byte to read.
        assert_eq!(
            decode_copy(&frame_with_valid_crc(&[])),
            Err(DecodeError::FrameTooShort)
        );
    }

    #[test]
    fn any_flipped_bit_under_cobs_is_a_crc_error() {
        // Includes the version byte: a damaged one must read as corruption,
        // not as another version, so the CRC is checked first.
        for display in displays() {
            let mut payload = [0u8; 1024];
            let payload = postcard::to_slice(&display, &mut payload).unwrap();
            let unencoded = with_valid_crc(&[&[VERSION_BYTE], &*payload].concat());

            for byte_index in 0..unencoded.len() {
                for bit in 0..8 {
                    let mut corrupted = unencoded.clone();
                    corrupted[byte_index] ^= 1 << bit;

                    assert_eq!(
                        decode_copy(&cobs_frame(&corrupted)),
                        Err(DecodeError::IncorrectCrc),
                        "flipped bit {bit} of byte {byte_index}"
                    );
                }
            }
        }
    }

    #[test]
    fn any_flipped_bit_on_the_wire_is_rejected() {
        // Flips COBS code bytes too, so the error can be COBS or CRC. What
        // matters is that nothing damaged is ever drawn, and nothing panics.
        for display in displays() {
            let frame = encoded_frame(&display);

            for byte_index in 0..frame.len() {
                for bit in 0..8 {
                    let mut corrupted = frame.clone();
                    corrupted[byte_index] ^= 1 << bit;

                    assert!(
                        decode_copy(&corrupted).is_err(),
                        "flipped bit {bit} of byte {byte_index} went undetected"
                    );
                }
            }
        }
    }

    #[test]
    fn frame_with_its_start_or_end_missing_is_rejected() {
        // Dropped UART bytes, or a receiver that joined mid-frame.
        for display in displays() {
            let frame = encoded_frame(&display);

            for cut in 1..frame.len() {
                assert!(decode_copy(&frame[..cut]).is_err(), "first {cut} bytes");
                assert!(decode_copy(&frame[cut..]).is_err(), "without first {cut}");
            }
        }
    }

    #[test]
    fn unknown_version_is_rejected() {
        for version in [0, VERSION_BYTE + 1, u8::MAX] {
            assert_eq!(
                decode_copy(&frame_with_valid_crc(&[version, 0x00])),
                Err(DecodeError::IncorrectVersion(version))
            );
        }
    }

    #[test]
    fn version_is_checked_before_the_payload() {
        // Another version's payload needn't parse as this one's. The error
        // has to say "version", or a firmware mismatch looks like corruption.
        let version = VERSION_BYTE + 1;

        assert_eq!(
            decode_copy(&frame_with_valid_crc(&[version, 0xFF, 0xFF])),
            Err(DecodeError::IncorrectVersion(version))
        );
        assert_eq!(
            decode_copy(&frame_with_valid_crc(&[version])),
            Err(DecodeError::IncorrectVersion(version))
        );
    }

    #[test]
    fn malformed_payload_is_rejected() {
        let nine_arrivals = [&[0x04, 0x09][..], &[0x00; 9 * 4]].concat();
        let cases: [(&str, &[u8]); 4] = [
            ("no payload", &[]),
            ("unknown variant", &[0x05]),
            ("list shorter than its length", &[0x04, 0x01]),
            ("more than MAX_ARRIVALS", &nine_arrivals),
        ];

        for (case, payload) in cases {
            let frame = frame_with_valid_crc(&[&[VERSION_BYTE], payload].concat());
            let result = decode_copy(&frame);

            assert!(
                matches!(result, Err(DecodeError::MalformedFrame)),
                "{case}: {result:?}"
            );
        }
    }

    #[test]
    fn bytes_after_the_payload_are_rejected() {
        // A valid CRC, so these bytes were sent on purpose: the sender's
        // format isn't this one.
        for leftover in [0x00, 0x01, 0xFF] {
            assert_eq!(
                decode_copy(&frame_with_valid_crc(&[VERSION_BYTE, 0x01, leftover])),
                Err(DecodeError::TrailingBytes)
            );
        }
    }

    #[test]
    fn frame_longer_than_max_frame_len_is_rejected() {
        // decode needs no length limit of its own: a frame this long fails
        // the CRC, or has bytes left over after the payload.
        let mut noise = vec![0x01; MAX_FRAME_LEN + 1];
        assert_eq!(decode(&mut noise), Err(DecodeError::IncorrectCrc));

        let padding = [0x07; MAX_FRAME_LEN];
        let frame = frame_with_valid_crc(&[&[VERSION_BYTE, 0x01], &padding[..]].concat());
        assert!(frame.len() > MAX_FRAME_LEN);
        assert_eq!(decode_copy(&frame), Err(DecodeError::TrailingBytes));
    }
}
