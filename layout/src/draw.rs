use crate::{
    messages::ALL_MESSAGES,
    screen::{Kind, Screen},
};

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

pub fn status_screen<const ROWS: usize, const COLS: usize>(message: &[&str]) -> Screen<ROWS, COLS> {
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
}
