use crate::{messages::ALL_MESSAGES, screen::Screen};

const fn all_fit<const ROWS: usize, const COLS: usize>() -> bool {
    let mut i = 0;
    while i < ALL_MESSAGES.len() {
        if !Screen::<ROWS, COLS>::fits(ALL_MESSAGES[i]) {
            return false;
        }
        i += 1
    }
    true
}

pub fn status_screen<const ROWS: usize, const COLS: usize>(message: &[&str]) -> Screen<ROWS, COLS> {
    const { assert!(all_fit::<ROWS, COLS>(), "a message does not fit the grid") };
    let mut screen = Screen::<ROWS, COLS>::empty();
    for (i, &line) in message.iter().enumerate() {
        screen.write_center(i, line, crate::screen::Kind::Status);
    }
    screen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::{Cell, Kind};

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
