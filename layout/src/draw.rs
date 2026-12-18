//! Turns the sign's state into a [`Screen`]: arrival rows, or a status
//! message.

use core::fmt::Write;
use protocol::client_display::{ArrivalList, ClientDisplay};

use crate::{
    layout_state::LayoutState,
    messages::{
        ALL_MESSAGES, CONFIG_ERROR, LOADING, NETWORK_ERROR, NO_FRAME_SINCE_BOOT, STALE,
        WAITING_FOR_SELECTION,
    },
    screen::{Kind, Screen},
};

/// How long a frame stays fresh. Should be several of the server's
/// heartbeats, so one missed frame never trips it.
const STALE_AFTER_SECS: u64 = 90;
const STALE_AFTER_MS: u64 = STALE_AFTER_SECS * 1000;

/// The most minutes an arrival can show: `seconds` is a `u16`.
const MAX_MINUTES: u16 = u16::MAX / 60;
/// Cells for the widest minutes.
const MINUTES_COLS: usize = MAX_MINUTES.ilog10() as usize + 1;
/// The narrowest row that shows a route and the widest minutes without
/// them overlapping: route (1) + minutes + gap (1).
const MIN_ARRIVAL_COLS: usize = 1 + MINUTES_COLS + 1;

/// The screen for `state` at `now_ms`.
///
/// A frame older than the stale timeout shows the stale message, whatever
/// it held. `now_ms` comes from the same monotonic clock as the frame's
/// `received_at_ms`; an earlier `now_ms` counts as fresh.
pub fn draw<const ROWS: usize, const COLS: usize>(
    state: &LayoutState,
    now_ms: u64,
) -> Screen<ROWS, COLS> {
    match state {
        LayoutState::Received {
            client_display,
            received_at_ms,
        } => {
            if now_ms.saturating_sub(*received_at_ms) > STALE_AFTER_MS {
                return status_screen(STALE);
            }
            match client_display {
                ClientDisplay::WaitingForSelection => status_screen(WAITING_FOR_SELECTION),
                ClientDisplay::Loading => status_screen(LOADING),
                ClientDisplay::NetworkError => status_screen(NETWORK_ERROR),
                ClientDisplay::ConfigError => status_screen(CONFIG_ERROR),
                ClientDisplay::Arrivals(arrival_list) => arrivals_screen(arrival_list),
            }
        }
        LayoutState::NoFrameSinceBoot => status_screen(NO_FRAME_SINCE_BOOT),
    }
}

/// Whether every message in [`ALL_MESSAGES`] fits the grid.
const fn all_fit<const ROWS: usize, const COLS: usize>() -> bool {
    let mut i = 0;
    while i < ALL_MESSAGES.len() {
        if !Screen::<ROWS, COLS>::fits(ALL_MESSAGES[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// One arrival per row, soonest first: the route, the headsign, then the
/// minutes in the last columns. The minutes are written last, so a long
/// headsign is cut to make room. A late train's minutes are
/// [`Kind::Delay`].
fn arrivals_screen<const ROWS: usize, const COLS: usize>(
    arrival_list: &ArrivalList,
) -> Screen<ROWS, COLS> {
    const { assert!(COLS >= MIN_ARRIVAL_COLS, "grid too narrow to show arrivals") }
    let mut screen = Screen::<ROWS, COLS>::empty();
    let arrivals = arrival_list.as_slice();
    for (row, arrival) in arrivals.iter().take(ROWS).enumerate() {
        let mut curr = 0;

        // Write Route
        curr += screen.write(row, curr, arrival.route_id(), Kind::Route);
        curr += screen.write_empty_cell(row, curr);

        // Write Headsign
        screen.write(row, curr, arrival.headsign(), Kind::Headsign);

        // Write Time
        let mins = arrival.seconds() / 60;
        let mut arrival_time_buf = heapless::String::<MINUTES_COLS>::new();

        let result = write!(arrival_time_buf, "{mins}");
        debug_assert!(result.is_ok(), "MINUTES_COLS too small for {mins}");

        curr = COLS.saturating_sub(arrival_time_buf.len());
        if let Some(gap) = curr.checked_sub(1) {
            screen.write_empty_cell(row, gap);
        }

        let kind = if let Some(delay_secs) = arrival.delay()
            && delay_secs > 0
        {
            Kind::Delay
        } else {
            Kind::Mins
        };
        screen.write(row, curr, arrival_time_buf.as_str(), kind);
    }
    screen
}

/// `message`, one line per row, centered both ways.
pub(crate) fn status_screen<const ROWS: usize, const COLS: usize>(
    message: &[&str],
) -> Screen<ROWS, COLS> {
    const { assert!(all_fit::<ROWS, COLS>(), "a message does not fit the grid") };

    // center vertically
    let mut screen = Screen::<ROWS, COLS>::empty();
    let buffer = ROWS.saturating_sub(message.len()) / 2;

    for (i, &line) in message.iter().enumerate() {
        screen.write_center(buffer + i, line, Kind::Status);
    }
    screen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Cell;

    // The two real grids, ROWS first: the HUB75 panel and the ILI9341 at
    // scale 3
    type Hub75 = Screen<3, 10>;
    type Ili9341 = Screen<10, 17>;

    fn row_text(row: &[Cell]) -> String {
        row.iter().map(Cell::ch).collect()
    }

    // The rows with text on them, top to bottom, without the padding. Says
    // nothing about which row the message starts on, so these tests hold
    // whether a message sits at the top or is centered vertically.
    fn shown_lines<const ROWS: usize, const COLS: usize>(
        screen: &Screen<ROWS, COLS>,
    ) -> Vec<String> {
        screen
            .cells()
            .iter()
            .map(|row| row_text(row))
            .filter(|text| !text.trim().is_empty())
            .map(|text| text.trim().to_string())
            .collect()
    }

    // Says which message doesn't fit when the compile-time check fails,
    // since a failed `const` assert can't
    #[test]
    fn every_message_fits_both_grids() {
        for (i, message) in ALL_MESSAGES.iter().enumerate() {
            assert!(
                Hub75::fits(message),
                "message {i} {message:?} doesn't fit the HUB75"
            );
            assert!(
                Ili9341::fits(message),
                "message {i} {message:?} doesn't fit the ILI9341"
            );
        }
    }

    fn assert_draws_every_line_in_order<const ROWS: usize, const COLS: usize>() {
        for message in ALL_MESSAGES {
            let screen = status_screen::<ROWS, COLS>(message);

            assert_eq!(shown_lines(&screen), message, "{ROWS}x{COLS}");
        }
    }

    #[test]
    fn every_message_draws_every_line_in_order_on_the_hub75() {
        assert_draws_every_line_in_order::<3, 10>();
    }

    #[test]
    fn every_message_draws_every_line_in_order_on_the_ili9341() {
        assert_draws_every_line_in_order::<10, 17>();
    }

    fn assert_lines_are_centered<const ROWS: usize, const COLS: usize>() {
        for message in ALL_MESSAGES {
            let screen = status_screen::<ROWS, COLS>(message);

            for row in screen.cells() {
                let text = row_text(row);
                let line = text.trim();
                if line.is_empty() {
                    continue;
                }
                let padding = text.len() - text.trim_start().len();
                assert_eq!(
                    padding,
                    (COLS - line.len()) / 2,
                    "{line:?} on {ROWS}x{COLS}"
                );
            }
        }
    }

    #[test]
    fn every_line_is_centered_on_the_hub75() {
        assert_lines_are_centered::<3, 10>();
    }

    #[test]
    fn every_line_is_centered_on_the_ili9341() {
        assert_lines_are_centered::<10, 17>();
    }

    // Vertical centering: a message starts on row (ROWS - lines) / 2, so an
    // odd spare row goes at the bottom, as an odd spare column goes on the
    // right.

    // The indexes of the rows with text on them, top to bottom
    fn text_rows<const ROWS: usize, const COLS: usize>(screen: &Screen<ROWS, COLS>) -> Vec<usize> {
        screen
            .cells()
            .iter()
            .enumerate()
            .filter(|(_, row)| row.iter().any(|cell| cell.ch() != ' '))
            .map(|(i, _)| i)
            .collect()
    }

    fn assert_messages_are_centered_vertically<const ROWS: usize, const COLS: usize>() {
        for message in ALL_MESSAGES {
            let screen = status_screen::<ROWS, COLS>(message);

            let start = (ROWS - message.len()) / 2;
            let expected: Vec<usize> = (start..start + message.len()).collect();
            assert_eq!(text_rows(&screen), expected, "{message:?} on {ROWS}x{COLS}");
        }
    }

    #[test]
    fn every_message_is_centered_vertically_on_the_hub75() {
        assert_messages_are_centered_vertically::<3, 10>();
    }

    #[test]
    fn every_message_is_centered_vertically_on_the_ili9341() {
        assert_messages_are_centered_vertically::<10, 17>();
    }

    // The same rule as worked examples, so a reader can see where things land

    #[test]
    fn on_the_hub75_one_line_is_in_the_middle_row() {
        assert_eq!(text_rows(&status_screen::<3, 10>(&["Loading"])), [1]);
    }

    #[test]
    fn on_the_hub75_two_lines_leave_the_bottom_row_blank() {
        assert_eq!(
            text_rows(&status_screen::<3, 10>(&["Network", "Error"])),
            [0, 1]
        );
    }

    #[test]
    fn on_the_hub75_three_lines_fill_the_screen() {
        let screen = status_screen::<3, 10>(&["Waiting", "For", "Selection"]);

        assert_eq!(text_rows(&screen), [0, 1, 2]);
    }

    #[test]
    fn on_the_ili9341_one_line_has_four_rows_above_and_five_below() {
        assert_eq!(text_rows(&status_screen::<10, 17>(&["Loading"])), [4]);
    }

    #[test]
    fn on_the_ili9341_three_lines_are_rows_three_to_five() {
        let screen = status_screen::<10, 17>(&["Waiting", "For", "Selection"]);

        assert_eq!(text_rows(&screen), [3, 4, 5]);
    }

    #[test]
    fn a_message_with_more_lines_than_rows_starts_at_the_top_and_is_cut() {
        // The const check covers the message table, not this argument: too
        // many lines must not panic
        let screen = status_screen::<3, 10>(&["A", "B", "C", "D"]);

        assert_eq!(shown_lines(&screen), ["A", "B", "C"]);
    }

    // Every letter is Status, and a row without text is left Empty. A space
    // inside a line ("No Data") is Status too, so spaces in a row with text
    // aren't checked.
    fn assert_text_is_status_and_blank_rows_are_empty<const ROWS: usize, const COLS: usize>() {
        for message in ALL_MESSAGES {
            let screen = status_screen::<ROWS, COLS>(message);

            for row in screen.cells() {
                let blank = row.iter().all(|cell| cell.ch() == ' ');
                for cell in row {
                    if blank {
                        assert_eq!(cell.kind(), Kind::Empty, "{message:?} on {ROWS}x{COLS}");
                    } else if cell.ch() != ' ' {
                        assert_eq!(cell.kind(), Kind::Status, "{message:?} on {ROWS}x{COLS}");
                    }
                }
            }
        }
    }

    #[test]
    fn message_text_is_tagged_status_on_both_grids() {
        assert_text_is_status_and_blank_rows_are_empty::<3, 10>();
        assert_text_is_status_and_blank_rows_are_empty::<10, 17>();
    }

    // draw: which screen a state shows at a given time

    // The stale timeout. Swap for the crate's named const once it exists.
    const STALE_AFTER_MS: u64 = 90_000;

    fn received(client_display: ClientDisplay, received_at_ms: u64) -> LayoutState {
        LayoutState::Received {
            client_display,
            received_at_ms,
        }
    }

    fn arrivals(rows: &[(&str, &str, u16, Option<i16>)]) -> ClientDisplay {
        ClientDisplay::Arrivals(ArrivalList::soonest(rows.iter().map(
            |&(route, headsign, seconds, delay)| {
                protocol::arrival::Arrival::new(route, headsign, seconds, delay).unwrap()
            },
        )))
    }

    #[test]
    fn each_fresh_status_shows_its_message() {
        let cases = [
            (ClientDisplay::WaitingForSelection, WAITING_FOR_SELECTION),
            (ClientDisplay::Loading, LOADING),
            (ClientDisplay::NetworkError, NETWORK_ERROR),
            (ClientDisplay::ConfigError, CONFIG_ERROR),
        ];

        for (client_display, message) in cases {
            let screen: Hub75 = draw(&received(client_display.clone(), 1_000), 1_000);

            assert_eq!(screen, status_screen(message), "{client_display:?}");
        }
    }

    #[test]
    fn no_frame_since_boot_shows_its_message() {
        let screen: Hub75 = draw(&LayoutState::NoFrameSinceBoot, 1_000);

        assert_eq!(screen, status_screen(NO_FRAME_SINCE_BOOT));
    }

    #[test]
    fn a_stale_status_shows_the_stale_message() {
        // The server died while the sign said Loading: it must not say
        // Loading forever
        let screen: Hub75 = draw(&received(ClientDisplay::Loading, 0), STALE_AFTER_MS + 1);

        assert_eq!(screen, status_screen(STALE));
    }

    #[test]
    fn stale_arrivals_show_the_stale_message() {
        let state = received(arrivals(&[("A", "Far Rock", 300, None)]), 0);

        let screen: Hub75 = draw(&state, STALE_AFTER_MS + 1);

        assert_eq!(screen, status_screen(STALE));
    }

    #[test]
    fn exactly_the_timeout_is_still_fresh() {
        let screen: Hub75 = draw(&received(ClientDisplay::Loading, 0), STALE_AFTER_MS);

        assert_eq!(screen, status_screen(LOADING));
    }

    #[test]
    fn the_timeout_counts_from_the_receive_time() {
        let at = 1_000_000;
        let state = received(ClientDisplay::Loading, at);

        let fresh: Hub75 = draw(&state, at + STALE_AFTER_MS);
        let stale: Hub75 = draw(&state, at + STALE_AFTER_MS + 1);

        assert_eq!(fresh, status_screen(LOADING));
        assert_eq!(stale, status_screen(STALE));
    }

    #[test]
    fn a_now_before_the_receive_time_counts_as_fresh() {
        // Stamped just after `now` was read: milliseconds old, not stale,
        // and the subtraction must not underflow
        let screen: Hub75 = draw(&received(ClientDisplay::Loading, 5_000), 1_000);

        assert_eq!(screen, status_screen(LOADING));
    }

    // Delay is color only: a late train's minutes are tagged Delay instead
    // of Mins (decision 2026-12-18). Each case is far from any sensible
    // threshold, so these hold whatever the threshold turns out to be.

    fn minute_kinds(delay: Option<i16>) -> Vec<Kind> {
        // A headsign without digits, so every digit on the row is minutes
        let state = received(arrivals(&[("A", "Far Rock", 300, delay)]), 0);
        let screen: Hub75 = draw(&state, 0);

        screen.cells()[0]
            .iter()
            .filter(|cell| cell.ch().is_ascii_digit())
            .map(Cell::kind)
            .collect()
    }

    #[test]
    fn a_train_running_well_late_has_its_minutes_tagged_delay() {
        let kinds = minute_kinds(Some(600));

        assert!(!kinds.is_empty(), "no minutes on the row");
        assert!(kinds.iter().all(|&kind| kind == Kind::Delay), "{kinds:?}");
    }

    #[test]
    fn a_train_on_time_has_its_minutes_tagged_mins() {
        let kinds = minute_kinds(Some(0));

        assert!(!kinds.is_empty(), "no minutes on the row");
        assert!(kinds.iter().all(|&kind| kind == Kind::Mins), "{kinds:?}");
    }

    #[test]
    fn a_train_running_early_has_its_minutes_tagged_mins() {
        let kinds = minute_kinds(Some(-120));

        assert!(!kinds.is_empty(), "no minutes on the row");
        assert!(kinds.iter().all(|&kind| kind == Kind::Mins), "{kinds:?}");
    }

    // The longest minutes the type allows: u16::MAX seconds is 1092 minutes,
    // 4 digits, the width MINUTES_COLS is derived from. If MINUTES_COLS is
    // ever too small, the write into the buffer fails and the minutes
    // vanish from the row, so this fails.
    fn assert_the_most_minutes_end_in_the_last_column<const ROWS: usize, const COLS: usize>() {
        let state = received(arrivals(&[("A", "Far Rockaway", u16::MAX, None)]), 0);

        let screen: Screen<ROWS, COLS> = draw(&state, 0);

        let row = row_text(&screen.cells()[0]);
        assert!(row.ends_with(" 1092"), "{row:?} on {ROWS}x{COLS}");
        assert!(row.starts_with('A'), "{row:?} on {ROWS}x{COLS}");
    }

    #[test]
    fn the_most_minutes_end_in_the_last_column_on_the_hub75() {
        assert_the_most_minutes_end_in_the_last_column::<3, 10>();
    }

    #[test]
    fn the_most_minutes_end_in_the_last_column_on_the_ili9341() {
        assert_the_most_minutes_end_in_the_last_column::<10, 17>();
    }

    #[test]
    fn a_train_with_no_delay_reported_has_its_minutes_tagged_mins() {
        let kinds = minute_kinds(None);

        assert!(!kinds.is_empty(), "no minutes on the row");
        assert!(kinds.iter().all(|&kind| kind == Kind::Mins), "{kinds:?}");
    }
}
