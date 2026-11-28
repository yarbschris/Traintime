//! Frames: how a [`ClientDisplay`] travels over the UART link.
//!
//! A frame is built in three layers:
//!
//! ```text
//! unencoded:  [version: 1 byte][postcard(ClientDisplay)][CRC-32: 4 bytes, little-endian]
//! frame:      COBS(unencoded)
//! on wire:    frame, then the 00 delimiter
//! ```
//!
//! - **Version:** [`VERSION_BYTE`], so a receiver can drop frames in a format
//!   it doesn't know.
//! - **Payload:** the display, serialized with `postcard`.
//! - **CRC:** CRC-32/ISO-HDLC over the version and the payload. Covering the
//!   version means a damaged version byte reads as corruption, not as a newer
//!   sender.
//! - **COBS:** removes every `00` from the bytes above, so the
//!   [`DELIMITER`](crate::DELIMITER) marks the end of a frame and nothing
//!   else.
//!
//! For example, [`ClientDisplay::WaitingForSelection`] (variant `00`):
//!
//! ```text
//! unencoded:     01 00 BE 23 C2 58
//!                ^^ ^^ ^^^^^^^^^^^ CRC 0x58C223BE
//!                |  payload
//!                version
//! on wire:    02 01 05 BE 23 C2 58 00
//!             ^^    ^^             ^^ delimiter
//!             COBS code bytes
//! ```
//!
//! A receiver collects bytes up to the delimiter, then undoes the layers in
//! reverse: COBS, CRC check, version check, `postcard`. A frame that fails any
//! step is dropped whole. Nothing is resent, because every frame is the whole
//! screen: the next good one replaces whatever was lost.
//!
//! The largest frame is [`MAX_BYTES_ON_WIRE`] bytes, 58.6 ms at 115200 baud.

use crate::{
    client_display::{CLIENT_DISPLAY_MAX_ENCODED_LEN, ClientDisplay},
    cobs::{cobs_encode, max_encoded_len},
    crc::{CRC_LEN, crc32},
};

const VERSION_LEN: usize = 1;

const UNENCODED_MAX_LEN: usize = VERSION_LEN + CLIENT_DISPLAY_MAX_ENCODED_LEN + CRC_LEN;
/// Maximum number of bytes on wire: a COBS-encoded `[Version][ClientDisplay][CRC]`
/// frame plus its `00` delimiter
pub const MAX_BYTES_ON_WIRE: usize = max_encoded_len(UNENCODED_MAX_LEN);
/// Maximum length of a frame of `[Version][ClientDisplay][CRC]`, excludes `00` delimiter
pub const MAX_FRAME_LEN: usize = MAX_BYTES_ON_WIRE - 1;
/// First byte of a frame before COBS, encodes the frame version. Frames with unrecognized version
/// are dropped. Bumped on breaking changes.
pub const VERSION_BYTE: u8 = 1;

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
/// Returns the bytes to put on the wire: a slice of the front of `out`, ending
/// with the [`DELIMITER`](crate::DELIMITER). See the [module docs](self) for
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
/// assert_eq!(on_wire, [0x02, 0x01, 0x05, 0xBE, 0x23, 0xC2, 0x58, 0x00]);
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

    // Write version byte to scratch and increment `filled` by `VERSION_LEN`
    scratch[0] = VERSION_BYTE;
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

    // COBS encode should never fail when UNENCODED_MAX_LEN and MAX_BYTES_ON_WIRE are calculated correctly
    let encoded = cobs_encode(&scratch[..filled], out).ok_or(EncodeError::IncorrectConstants)?;

    Ok(encoded)
}

/// Why a frame couldn't be encoded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    /// This error will only occur when an incorrectly defined constant, such as
    /// [MAX_BYTES_ON_WIRE], `UNENCODED_MAX_LEN`, [MAX_FRAME_LEN], `VERSION_LEN`,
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
    // and the payload: hex(zlib.crc32(bytes([0x01, 0x00]))) == 0x58c223be.
    // If one of these fails, the wire format changed: bump the version.

    #[test]
    fn waiting_for_selection_encodes_to_known_bytes() {
        #[rustfmt::skip]
        let expected = [
            0x02,                   // code byte
            0x01,                   // version
            0x05,                   // code byte, standing in for variant 0x00
            0xBE, 0x23, 0xC2, 0x58, // CRC 0x58C223BE, little-endian
            0x00,                   // delimiter
        ];

        assert_eq!(encode_to_vec(&ClientDisplay::WaitingForSelection), expected);
    }

    #[test]
    fn loading_encodes_to_known_bytes() {
        #[rustfmt::skip]
        let expected = [
            0x07,                   // code byte
            0x01,                   // version
            0x01,                   // variant: Loading
            0x28, 0x13, 0xC5, 0x2F, // CRC 0x2FC51328, little-endian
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
            0x1B,                   // code byte
            0x01,                   // version
            0x04,                   // variant: Arrivals
            0x01,                   // list length: 1
            0x02, b'G', b'S',       // route_id: len 2
            0x13,                   // headsign: len 19
            b'G', b'r', b'a', b'n', b'd', b' ',
            b'C', b'e', b'n', b't', b'r', b'a', b'l', b'-', b'4', b'2', b' ',
            b'S', b't',
            0x01,                   // code byte, standing in for minutes 0
            0x05,                   // code byte, standing in for delay None
            0xA8, 0xB5, 0x48, 0xB1, // CRC 0xB148B5A8, little-endian
            0x00,                   // delimiter
        ];

        assert_eq!(encode_to_vec(&display), expected);
    }

    #[test]
    fn zero_byte_in_the_crc_is_stuffed() {
        // Chosen because its CRC, 0x00AD5F62, has a zero byte, which lands
        // last. A CRC appended after COBS would put a stray 00 on the wire.
        let display = arrivals(&[Arrival::new("6", "Pelham Bay Park", 38, None).unwrap()]);

        #[rustfmt::skip]
        let expected = [
            0x17,                   // code byte
            0x01,                   // version
            0x04,                   // variant: Arrivals
            0x01,                   // list length: 1
            0x01, b'6',             // route_id: len 1
            0x0F,                   // headsign: len 15
            b'P', b'e', b'l', b'h', b'a', b'm', b' ',
            b'B', b'a', b'y', b' ',
            b'P', b'a', b'r', b'k',
            0x26,                   // minutes: 38
            0x04,                   // code byte, standing in for delay None
            0x62, 0x5F, 0xAD,       // CRC 0x00AD5F62, little-endian, first 3 bytes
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
        assert_eq!(MAX_BYTES_ON_WIRE, 675);
    }

    #[test]
    fn every_frame_is_version_payload_crc_under_cobs() {
        for display in displays() {
            let mut frame = encode_to_vec(&display);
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
}
