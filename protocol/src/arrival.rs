use heapless::String;
use serde::{Deserialize, Serialize};

/// Maximum length of a route ID, in bytes. Text is printable ASCII, so this
/// is also the limit in characters.
///
/// A transport limit, not a display limit: changing it means bumping the
/// protocol version.
pub const MAX_ROUTE_ID_LEN: usize = 10;
const _: () = assert!(
    MAX_ROUTE_ID_LEN < 128,
    "route_id length prefix must stay at 1 byte"
);
/// Maximum length of a headsign, in bytes. Text is printable ASCII, so this
/// is also the limit in characters.
///
/// A transport limit, not a display limit: changing it means bumping the
/// protocol version.
pub const MAX_HEADSIGN_LEN: usize = 64;
const _: () = assert!(
    MAX_HEADSIGN_LEN < 128,
    "headsign length prefix must stay at 1 byte"
);

/// The largest an [`Arrival`] can be once encoded with postcard, in bytes.
///
/// Worked out from the wire format; a test encodes a worst-case arrival and
/// checks this is exact.
pub const ARRIVAL_MAX_ENCODED_LEN: usize =
    // route_id: 1-byte length prefix + bytes
    (1 + MAX_ROUTE_ID_LEN)
    // headsign: 1-byte length prefix + bytes
    + (1 + MAX_HEADSIGN_LEN)
    // seconds: u16 varint, worst case 3 bytes
    + 3
    // delay: Some tag + zigzag i16 varint, worst case 3 bytes
    + (1 + 3);

/// One upcoming train at the selected station, as sent to the sign.
///
/// The field order is the order on the wire: reordering, adding or removing
/// a field means bumping the protocol version.
///
/// The route ID and headsign are printable ASCII (`' '` to `'~'`), whether
/// the arrival was built with [`Arrival::new`] or decoded: decoding applies
/// the same checks as `new` and fails on text that breaks the rule.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(try_from = "WireArrival")]
pub struct Arrival {
    route_id: String<MAX_ROUTE_ID_LEN>,
    headsign: String<MAX_HEADSIGN_LEN>,
    seconds: u16,
    delay: Option<i16>,
}

// What `Arrival` decodes into first. Deriving `Deserialize` on `Arrival`
// itself would fill its fields directly and skip `new`'s checks, so serde's
// `try_from` routes decoding through this and the `TryFrom` below. Its fields
// must match `Arrival`'s in order and type: `Arrival` encodes, this decodes.
#[derive(Deserialize)]
struct WireArrival {
    route_id: String<MAX_ROUTE_ID_LEN>,
    headsign: String<MAX_HEADSIGN_LEN>,
    seconds: u16,
    delay: Option<i16>,
}

// Runs `new`, so a decoded arrival passes the same checks as a built one.
impl TryFrom<WireArrival> for Arrival {
    type Error = ArrivalError;
    fn try_from(value: WireArrival) -> Result<Self, Self::Error> {
        Arrival::new(&value.route_id, &value.headsign, value.seconds, value.delay)
    }
}

impl Arrival {
    /// Builds an arrival, fitting it to the transport limits.
    ///
    /// A headsign longer than [`MAX_HEADSIGN_LEN`] bytes is truncated to the
    /// limit. A route ID is never truncated, because a shortened ID is a
    /// different route.
    ///
    /// Both are checked to be printable ASCII before anything else, across
    /// their whole length: text past the headsign limit is still checked.
    ///
    /// `seconds` and `delay` are taken as given: converting and saturating
    /// from the server's wider types is the caller's job.
    ///
    /// # Errors
    ///
    /// - [`ArrivalError::NonPrintableAscii`] if `route_id` or `headsign`
    ///   contains a character outside printable ASCII. Checked first, so it
    ///   wins over a too-long route ID.
    /// - [`ArrivalError::RouteIdTooLong`] if `route_id` is longer than
    ///   [`MAX_ROUTE_ID_LEN`] bytes.
    pub fn new(
        route_id: &str,
        headsign: &str,
        seconds: u16,
        delay: Option<i16>,
    ) -> Result<Self, ArrivalError> {
        // Text rule first, on the whole input, before any truncation.
        validate_printable_ascii(route_id)?;
        validate_printable_ascii(headsign)?;

        // A route ID that doesn't fit is an error, never truncated.
        let mut route_id_string: String<MAX_ROUTE_ID_LEN> = String::new();
        route_id_string
            .push_str(route_id)
            .map_err(|_| ArrivalError::RouteIdTooLong {
                len: route_id.len(),
            })?;

        // Push chars until one doesn't fit. Every char is one byte here, so
        // this cuts at exactly the limit.
        let mut headsign_string: String<MAX_HEADSIGN_LEN> = String::new();
        for character in headsign.chars() {
            if headsign_string.push(character).is_err() {
                break;
            }
        }

        Ok(Arrival {
            route_id: route_id_string,
            headsign: headsign_string,
            seconds,
            delay,
        })
    }

    /// The route ID as the feed gives it (e.g. `"6X"`), at most
    /// [`MAX_ROUTE_ID_LEN`] bytes. The layout uses it to pick the route's
    /// bullet and color.
    ///
    /// May be empty, if the feed sent an empty route ID. That's deliberate:
    /// the arrival is still worth showing, and how to draw a missing route is
    /// the layout's decision.
    pub fn route_id(&self) -> &str {
        &self.route_id
    }

    /// Where the train is going: the name of its last stop, at most
    /// [`MAX_HEADSIGN_LEN`] bytes. May have been truncated to that limit;
    /// fitting it to a display is the layout's job. May be empty.
    pub fn headsign(&self) -> &str {
        &self.headsign
    }

    /// Whole seconds until arrival, rounded down, counted from the realtime
    /// feed's timestamp (not from when the frame was sent: the feed can
    /// already be tens of seconds old by then). The sender saturates at
    /// `u16::MAX`.
    pub fn seconds(&self) -> u16 {
        self.seconds
    }

    /// The feed's reported delay, in seconds.
    ///
    /// Positive means late, negative means early, `Some(0)` means on time.
    /// `None` means the feed didn't report a delay, which is not the same as
    /// on time. The sender saturates at the `i16` range (about ±9 hours).
    pub fn delay(&self) -> Option<i16> {
        self.delay
    }
}

/// Checks that `text` is printable ASCII: `' '` (0x20) to `'~'` (0x7E).
///
/// Returns [`ArrivalError::NonPrintableAscii`] with the first character
/// outside that range. Empty text passes.
fn validate_printable_ascii(text: &str) -> Result<(), ArrivalError> {
    for ch in text.chars() {
        if !ch.is_ascii_graphic() && ch != ' ' {
            return Err(ArrivalError::NonPrintableAscii(ch));
        }
    }
    Ok(())
}

/// Why an [`Arrival`] couldn't be built.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ArrivalError {
    /// The route ID is longer than [`MAX_ROUTE_ID_LEN`] bytes.
    RouteIdTooLong {
        /// The length in bytes of the rejected `route_id`
        len: usize,
    },
    /// The route ID or headsign contains a character outside printable ASCII
    /// (`' '` to `'~'`): a control character, or anything non-ASCII.
    /// Holds the first such character.
    NonPrintableAscii(char),
}

impl core::error::Error for ArrivalError {}

impl core::fmt::Display for ArrivalError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ArrivalError::RouteIdTooLong { len } => {
                write!(
                    f,
                    "route_id is {len} bytes, limit is {MAX_ROUTE_ID_LEN} bytes"
                )
            }
            ArrivalError::NonPrintableAscii(ch) => {
                write!(f, "non-printable-ascii char: {ch:?}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headsign_at_limit_is_kept_whole() {
        let headsign = "a".repeat(MAX_HEADSIGN_LEN);

        let arrival = Arrival::new("6", &headsign, 4, None).unwrap();

        assert_eq!(arrival.headsign(), headsign);
    }

    #[test]
    fn headsign_over_limit_is_truncated_to_limit() {
        let headsign = "a".repeat(MAX_HEADSIGN_LEN + 1);

        let arrival = Arrival::new("6", &headsign, 4, None).unwrap();

        assert_eq!(arrival.headsign(), &headsign[..MAX_HEADSIGN_LEN]);
    }

    #[test]
    fn route_id_at_limit_is_accepted() {
        let route_id = "R".repeat(MAX_ROUTE_ID_LEN);

        let arrival = Arrival::new(&route_id, "Pelham Bay Park", 4, None).unwrap();

        assert_eq!(arrival.route_id(), route_id);
    }

    #[test]
    fn route_id_over_limit_is_rejected() {
        let route_id = "R".repeat(MAX_ROUTE_ID_LEN + 1);

        let result = Arrival::new(&route_id, "Pelham Bay Park", 4, None);

        assert_eq!(
            result,
            Err(ArrivalError::RouteIdTooLong {
                len: route_id.len()
            })
        );
    }

    #[test]
    fn empty_route_id_is_accepted() {
        // Deliberate: see `Arrival::route_id`. The layout handles a missing
        // route; `new` must not reject it.
        let arrival = Arrival::new("", "Pelham Bay Park", 4, None).unwrap();

        assert_eq!(arrival.route_id(), "");
    }

    // Text rule: route ID and headsign are printable ASCII, 0x20..=0x7E
    // (decision in TRAINTIME_TODO.md, "Protocol", 2026-12-07).

    /// Control characters just outside and inside the ASCII range: none of
    /// them is printable.
    const CONTROL_CHARS: [char; 7] = ['\0', '\t', '\n', '\r', '\x1B', '\x1F', '\x7F'];

    #[test]
    fn every_printable_ascii_char_is_accepted_in_both_fields() {
        // ' ' (0x20) and '~' (0x7E) are the edges of the range.
        for ch in ' '..='~' {
            let mut buf = [0u8; 4];
            let text = ch.encode_utf8(&mut buf);

            let arrival = Arrival::new(text, text, 4, None).unwrap();

            assert_eq!(arrival.route_id(), text);
            assert_eq!(arrival.headsign(), text);
        }
    }

    #[test]
    fn control_characters_are_rejected_in_the_route_id() {
        for ch in CONTROL_CHARS {
            let route_id = format!("6{ch}");

            let result = Arrival::new(&route_id, "Pelham Bay Park", 4, None);

            assert_eq!(result, Err(ArrivalError::NonPrintableAscii(ch)), "{ch:?}");
        }
    }

    #[test]
    fn control_characters_are_rejected_in_the_headsign() {
        for ch in CONTROL_CHARS {
            let headsign = format!("Pelham{ch}Bay Park");

            let result = Arrival::new("6", &headsign, 4, None);

            assert_eq!(result, Err(ArrivalError::NonPrintableAscii(ch)), "{ch:?}");
        }
    }

    #[test]
    fn non_ascii_in_the_route_id_is_rejected_naming_the_char() {
        let result = Arrival::new("6é", "Pelham Bay Park", 4, None);

        assert_eq!(result, Err(ArrivalError::NonPrintableAscii('é')));
    }

    #[test]
    fn non_ascii_in_the_headsign_is_rejected_naming_the_first_bad_char() {
        let result = Arrival::new("S1", "Köln Hbf → Düsseldorf", 4, None);

        assert_eq!(result, Err(ArrivalError::NonPrintableAscii('ö')));
    }

    #[test]
    fn non_ascii_past_the_headsign_limit_is_still_rejected() {
        // The bad char would be cut off by truncation, but the check runs on
        // the whole input: the sink should never send it, so it's a bug either
        // way.
        let headsign = "a".repeat(MAX_HEADSIGN_LEN) + "é";

        let result = Arrival::new("6", &headsign, 4, None);

        assert_eq!(result, Err(ArrivalError::NonPrintableAscii('é')));
    }

    #[test]
    fn empty_headsign_is_accepted() {
        let arrival = Arrival::new("6", "", 4, None).unwrap();

        assert_eq!(arrival.headsign(), "");
    }

    // Decoding must enforce the rule too: derived `Deserialize` builds the
    // struct field by field and never calls `new`. Bytes are written by hand
    // because `new` won't build a bad arrival to encode.

    #[test]
    fn decoding_rejects_non_ascii_in_the_route_id() {
        #[rustfmt::skip]
        let bytes = [
            0x02, 0xC3, 0xA9,   // route_id: len 2, "é"
            0x00,               // headsign: len 0
            0x04,               // seconds: 4
            0x00,               // delay: None
        ];

        let result = postcard::from_bytes::<Arrival>(&bytes);

        assert_eq!(result, Err(postcard::Error::SerdeDeCustom));
    }

    #[test]
    fn decoding_rejects_non_ascii_in_the_headsign() {
        #[rustfmt::skip]
        let bytes = [
            0x01, b'6',                         // route_id: len 1, "6"
            0x04, b'K', 0xC3, 0xB6, b'n',       // headsign: len 4, "Kön"
            0x04,                               // seconds: 4
            0x00,                               // delay: None
        ];

        let result = postcard::from_bytes::<Arrival>(&bytes);

        assert_eq!(result, Err(postcard::Error::SerdeDeCustom));
    }

    #[test]
    fn decoding_rejects_a_control_character_in_the_headsign() {
        #[rustfmt::skip]
        let bytes = [
            0x01, b'6',                         // route_id: len 1, "6"
            0x03, b'a', b'\n', b'b',            // headsign: len 3, "a\nb"
            0x04,                               // seconds: 4
            0x00,                               // delay: None
        ];

        let result = postcard::from_bytes::<Arrival>(&bytes);

        assert_eq!(result, Err(postcard::Error::SerdeDeCustom));
    }

    #[test]
    fn decoding_accepts_an_empty_headsign() {
        #[rustfmt::skip]
        let bytes = [
            0x01, b'6',                         // route_id: len 1, "6"
            0x00,                               // headsign: len 0
            0x04,                               // seconds: 4
            0x00,                               // delay: None
        ];

        let decoded = postcard::from_bytes::<Arrival>(&bytes).unwrap();

        assert_eq!(decoded, Arrival::new("6", "", 4, None).unwrap());
    }

    #[test]
    fn arrival_round_trips_through_postcard() {
        let arrivals = [
            Arrival::new("6", "Pelham Bay Park", 4, Some(-90)).unwrap(),
            Arrival::new("GS", "Grand Central-42 St", 0, None).unwrap(),
            Arrival::new("FS", "Franklin Av", u16::MAX, Some(i16::MIN)).unwrap(),
        ];

        for arrival in arrivals {
            let mut buf = [0u8; 256];
            let encoded = postcard::to_slice(&arrival, &mut buf).unwrap();
            let decoded: Arrival = postcard::from_bytes(encoded).unwrap();

            assert_eq!(decoded, arrival);
        }
    }

    #[test]
    fn worst_case_arrival_encodes_to_exactly_the_max_len() {
        // Every field at its largest encoding. i16::MIN zigzags to 65535, the
        // largest zigzag value, so it's the true worst case for `delay`.
        let arrival = Arrival::new(
            &"R".repeat(MAX_ROUTE_ID_LEN),
            &"a".repeat(MAX_HEADSIGN_LEN),
            u16::MAX,
            Some(i16::MIN),
        )
        .unwrap();

        let mut buf = [0u8; 256];
        let encoded = postcard::to_slice(&arrival, &mut buf).unwrap();

        // Equality, not <=: an overestimate is a wrong number too.
        assert_eq!(encoded.len(), ARRIVAL_MAX_ENCODED_LEN);
    }

    #[test]
    fn arrival_encodes_to_known_bytes() {
        // Golden bytes, worked out by hand from the postcard wire format.
        // Pins the field order and encodings: if this fails, the wire format
        // changed, and the protocol version needs a bump.
        let arrival = Arrival::new("6", "Pelham Bay Park", 4, Some(-90)).unwrap();

        #[rustfmt::skip]
        let expected = [
            0x01, b'6',                         // route_id: len 1, "6"
            0x0F,                               // headsign: len 15
            b'P', b'e', b'l', b'h', b'a', b'm', b' ',
            b'B', b'a', b'y', b' ',
            b'P', b'a', b'r', b'k',
            0x04,                               // seconds: 4
            0x01, 0xB3, 0x01,                   // delay: Some, zigzag(-90) = 179
        ];

        let mut buf = [0u8; 256];
        let encoded = postcard::to_slice(&arrival, &mut buf).unwrap();

        assert_eq!(encoded, expected);
    }
}
