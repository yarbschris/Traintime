//! The character grid a display draws, and how text gets onto it.

/// What a cell's text is, so a driver can draw each kind its own way.
///
/// Layout decides the kind of every cell; each driver decides what a kind
/// looks like: its colors, and any shape such as a route bullet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A route ID, such as `6` or `GS`.
    Route,
    /// Where the train is going.
    Headsign,
    /// Minutes until the train arrives.
    Mins,
    /// Minutes until a train that's running late.
    Delay,
    /// Nothing to draw. A driver can skip these cells or clear them to the
    /// background.
    Empty,
    /// A message about the sign itself rather than a train, such as a
    /// network error.
    Status,
}

/// One character-sized place on the screen: a character, and the kind of
/// text it belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    ch: char,
    kind: Kind,
}

impl Cell {
    /// The character to draw here.
    pub fn ch(&self) -> char {
        self.ch
    }

    /// The kind of text the character belongs to.
    pub fn kind(&self) -> Kind {
        self.kind
    }
}

/// A fixed grid of `ROWS` × `COLS` cells: everything a display shows,
/// before it becomes pixels.
///
/// The size is part of the type because each display's grid is fixed when
/// its firmware is built, so the grid always fits the display and there's
/// no size to check at runtime. Build one with [`Screen::empty`], fill it
/// with [`Screen::write`], and a driver reads it back with
/// [`Screen::cells`], drawing one glyph per cell.
///
/// Not `Copy`, on purpose: a large screen is kilobytes, so copying one
/// should be a visible `.clone()`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Screen<const ROWS: usize, const COLS: usize> {
    cells: [[Cell; COLS]; ROWS],
}

impl<const ROWS: usize, const COLS: usize> Screen<ROWS, COLS> {
    /// A screen with every cell blank: a space, of kind [`Kind::Empty`].
    pub fn empty() -> Self {
        Screen {
            cells: [[Cell {
                ch: ' ',
                kind: Kind::Empty,
            }; COLS]; ROWS],
        }
    }

    /// Writes `text` into `row`, starting at column `col`, and tags each
    /// cell it writes with `kind`.
    ///
    /// Each `char` fills one cell, so text should be printable ASCII. Returns
    /// the number of cells written, which is also how far the text reached:
    /// the next piece of the row can start at `col` plus the returned count.
    ///
    /// - Text that would run past the last column is dropped. Nothing wraps
    ///   to the next row.
    /// - A `row` or `col` off the grid writes nothing and returns 0.
    /// - Cells outside the written range keep what they had, so a row can be
    ///   built in pieces.
    pub fn write(&mut self, row: usize, col: usize, text: &str, kind: Kind) -> usize {
        let mut written: usize = 0;
        if let Some(column_array) = self.cells.get_mut(row)
            && let Some(slice) = column_array.get_mut(col..)
        {
            for (cell, ch) in slice.iter_mut().zip(text.chars()) {
                cell.ch = ch;
                cell.kind = kind;
                written += 1;
            }
        }
        written
    }

    /// Blanks one cell, as [`Kind::Empty`]. Returns 1, or 0 off the grid.
    pub fn write_empty_cell(&mut self, row: usize, col: usize) -> usize {
        self.write(row, col, " ", Kind::Empty)
    }

    /// Like [`Screen::write`], but centered in the row. An odd spare cell
    /// goes on the right; text too long for the row starts at column 0.
    pub fn write_center(&mut self, row: usize, text: &str, kind: Kind) -> usize {
        let start = COLS.saturating_sub(text.chars().count()) / 2;
        self.write(row, start, text, kind)
    }

    /// The grid: rows from top to bottom, each with its cells from left to
    /// right.
    pub fn cells(&self) -> &[[Cell; COLS]; ROWS] {
        &self.cells
    }

    /// Whether `message`, one string per row, shows on this grid exactly as
    /// written: at most `ROWS` lines, each at most `COLS` characters, all
    /// printable ASCII (`' '` to `'~'`, the same rule as `protocol`).
    ///
    /// Takes no screen because the answer depends only on the grid size, so
    /// it can run in a `const` block: put a fixed message in one inside a
    /// function generic over the grid, and a firmware whose grid is too
    /// small for it fails to build instead of showing cut-off text.
    ///
    /// ```
    /// use layout::screen::Screen;
    ///
    /// const { assert!(Screen::<3, 10>::fits(&["NO DATA", "CHECK", "SERVER"])) };
    /// assert!(!Screen::<3, 10>::fits(&["NETWORK ERROR"]));
    /// ```
    pub const fn fits(message: &[&str]) -> bool {
        if message.len() > ROWS {
            return false;
        }

        let mut i: usize = 0;
        while i < message.len() {
            let line = message[i];
            if !is_printable_ascii(line) {
                return false;
            }

            if line.len() > COLS {
                return false;
            }
            i += 1;
        }
        true
    }
}

/// Whether every byte of `line` is printable ASCII, 0x20 to 0x7E.
///
/// The same rule as `protocol::arrival::validate_printable_ascii`: change
/// both together. Kept separate because that one isn't `const` and returns
/// the offending character. Checking bytes is enough: every byte of a
/// non-ASCII character is 0x80 or above, so it fails on its first.
const fn is_printable_ascii(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if !b.is_ascii_graphic() && b != b' ' {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2 rows of 5: small enough to see every cell in an assertion
    type Small = Screen<2, 5>;

    fn row_text<const ROWS: usize, const COLS: usize>(
        screen: &Screen<ROWS, COLS>,
        row: usize,
    ) -> String {
        screen.cells()[row].iter().map(Cell::ch).collect()
    }

    fn row_kinds<const ROWS: usize, const COLS: usize>(
        screen: &Screen<ROWS, COLS>,
        row: usize,
    ) -> Vec<Kind> {
        screen.cells()[row].iter().map(Cell::kind).collect()
    }

    #[test]
    fn empty_screen_is_spaces_tagged_empty() {
        let screen = Small::empty();

        for row in 0..2 {
            assert_eq!(row_text(&screen, row), "     ");
            assert_eq!(row_kinds(&screen, row), [Kind::Empty; 5]);
        }
    }

    #[test]
    fn short_text_is_written_and_the_rest_is_untouched() {
        let mut screen = Small::empty();

        let written = screen.write(0, 0, "AB", Kind::Headsign);

        assert_eq!(written, 2);
        assert_eq!(row_text(&screen, 0), "AB   ");
        assert_eq!(row_text(&screen, 1), "     ");
    }

    #[test]
    fn text_that_exactly_fills_the_row_is_all_written() {
        let mut screen = Small::empty();

        let written = screen.write(0, 0, "ABCDE", Kind::Headsign);

        assert_eq!(written, 5);
        assert_eq!(row_text(&screen, 0), "ABCDE");
    }

    #[test]
    fn text_past_the_edge_is_cut_there() {
        let mut screen = Small::empty();

        let written = screen.write(0, 0, "ABCDEF", Kind::Headsign);

        assert_eq!(written, 5);
        assert_eq!(row_text(&screen, 0), "ABCDE");
        // Nothing spills onto the next row
        assert_eq!(row_text(&screen, 1), "     ");
    }

    #[test]
    fn writing_mid_row_leaves_the_cells_either_side_alone() {
        let mut screen = Small::empty();
        screen.write(1, 0, "abcde", Kind::Headsign);

        let written = screen.write(1, 2, "Z", Kind::Mins);

        assert_eq!(written, 1);
        assert_eq!(row_text(&screen, 1), "abZde");
        assert_eq!(
            row_kinds(&screen, 1),
            [
                Kind::Headsign,
                Kind::Headsign,
                Kind::Mins,
                Kind::Headsign,
                Kind::Headsign
            ]
        );
    }

    #[test]
    fn written_cells_carry_the_kind() {
        let mut screen = Small::empty();

        screen.write(0, 1, "6", Kind::Route);

        assert_eq!(
            row_kinds(&screen, 0),
            [
                Kind::Empty,
                Kind::Route,
                Kind::Empty,
                Kind::Empty,
                Kind::Empty
            ]
        );
    }

    #[test]
    fn a_multibyte_character_takes_one_cell() {
        let mut screen = Small::empty();

        // 4 characters, 5 bytes: counting bytes would return 5
        let written = screen.write(0, 0, "Café", Kind::Headsign);

        assert_eq!(written, 4);
        assert_eq!(row_text(&screen, 0), "Café ");
    }

    #[test]
    fn a_multibyte_character_past_the_edge_is_dropped_whole() {
        let mut screen = Small::empty();

        // é is 2 bytes and € is 3: room for 'B' and 'é', and € is left out
        let written = screen.write(0, 3, "Bé€", Kind::Headsign);

        assert_eq!(written, 2);
        assert_eq!(row_text(&screen, 0), "   Bé");
    }

    #[test]
    fn a_row_off_the_grid_writes_nothing() {
        let mut screen = Small::empty();

        let written = screen.write(2, 0, "AB", Kind::Headsign);

        assert_eq!(written, 0);
        assert_eq!(screen, Small::empty());
    }

    #[test]
    fn a_column_off_the_grid_writes_nothing() {
        let mut screen = Small::empty();

        assert_eq!(screen.write(0, 5, "AB", Kind::Headsign), 0);
        // Far enough out that `col + i` would overflow, which panics in a debug build
        assert_eq!(screen.write(0, usize::MAX, "AB", Kind::Headsign), 0);
        assert_eq!(screen, Small::empty());
    }

    #[test]
    fn empty_text_writes_nothing() {
        let mut screen = Small::empty();

        let written = screen.write(0, 0, "", Kind::Headsign);

        assert_eq!(written, 0);
        assert_eq!(screen, Small::empty());
    }

    // write_center: starts at (COLS - length) / 2, so an odd spare cell goes
    // on the right. Otherwise it behaves like `write`.

    #[test]
    fn centered_text_with_an_odd_number_of_spare_cells_leans_left() {
        let mut screen = Small::empty();

        let written = screen.write_center(0, "AB", Kind::Status);

        assert_eq!(written, 2);
        assert_eq!(row_text(&screen, 0), " AB  ");
    }

    #[test]
    fn centered_text_with_an_even_number_of_spare_cells_is_centered() {
        let mut screen = Small::empty();

        let written = screen.write_center(0, "ABC", Kind::Status);

        assert_eq!(written, 3);
        assert_eq!(row_text(&screen, 0), " ABC ");
    }

    #[test]
    fn centered_text_one_short_of_the_row_starts_at_the_left_edge() {
        let mut screen = Small::empty();

        // One spare cell: the start column is 0, not 0 - 1
        let written = screen.write_center(0, "ABCD", Kind::Status);

        assert_eq!(written, 4);
        assert_eq!(row_text(&screen, 0), "ABCD ");
    }

    #[test]
    fn centered_text_that_exactly_fills_the_row_is_all_written() {
        let mut screen = Small::empty();

        let written = screen.write_center(0, "ABCDE", Kind::Status);

        assert_eq!(written, 5);
        assert_eq!(row_text(&screen, 0), "ABCDE");
    }

    #[test]
    fn centered_text_too_long_for_the_row_starts_at_the_left_and_is_cut() {
        let mut screen = Small::empty();

        let written = screen.write_center(0, "ABCDEF", Kind::Status);

        assert_eq!(written, 5);
        assert_eq!(row_text(&screen, 0), "ABCDE");
        assert_eq!(row_text(&screen, 1), "     ");
    }

    #[test]
    fn centered_text_is_measured_in_characters_not_bytes() {
        let mut screen = Small::empty();

        // 1 character, 2 bytes: counting bytes would start it at column 1
        let written = screen.write_center(0, "é", Kind::Status);

        assert_eq!(written, 1);
        assert_eq!(row_text(&screen, 0), "  é  ");
    }

    #[test]
    fn centered_text_carries_the_kind_and_leaves_the_rest_of_the_row_alone() {
        let mut screen = Small::empty();
        screen.write(1, 0, "abcde", Kind::Headsign);

        screen.write_center(1, "Z", Kind::Status);

        assert_eq!(row_text(&screen, 1), "abZde");
        assert_eq!(
            row_kinds(&screen, 1),
            [
                Kind::Headsign,
                Kind::Headsign,
                Kind::Status,
                Kind::Headsign,
                Kind::Headsign
            ]
        );
    }

    #[test]
    fn centered_empty_text_writes_nothing() {
        let mut screen = Small::empty();

        let written = screen.write_center(0, "", Kind::Status);

        assert_eq!(written, 0);
        assert_eq!(screen, Small::empty());
    }

    #[test]
    fn centered_text_on_a_row_off_the_grid_writes_nothing() {
        let mut screen = Small::empty();

        let written = screen.write_center(2, "AB", Kind::Status);

        assert_eq!(written, 0);
        assert_eq!(screen, Small::empty());
    }

    // The two real grids, ROWS first: the HUB75 panel and the ILI9341 at
    // scale 3
    type Hub75 = Screen<3, 10>;
    type Ili9341 = Screen<10, 17>;

    #[test]
    fn an_empty_message_fits() {
        assert!(Small::fits(&[]));
    }

    #[test]
    fn a_message_with_fewer_lines_than_rows_fits() {
        assert!(Small::fits(&["AB"]));
    }

    #[test]
    fn a_message_that_exactly_fills_the_grid_fits() {
        assert!(Small::fits(&["ABCDE", "ABCDE"]));
    }

    #[test]
    fn one_line_too_many_does_not_fit() {
        assert!(!Small::fits(&["A", "B", "C"]));
    }

    #[test]
    fn a_line_one_character_too_long_does_not_fit() {
        assert!(!Small::fits(&["ABCDEF"]));
    }

    #[test]
    fn a_long_line_after_the_first_is_caught() {
        assert!(!Small::fits(&["AB", "ABCDEF"]));
    }

    // Text rule: printable ASCII, ' ' (0x20) to '~' (0x7E), the same rule as
    // `protocol`. Each line below is at most 5 bytes, so only the text rule
    // can reject it.

    #[test]
    fn the_ends_of_printable_ascii_fit() {
        assert!(Small::fits(&[" ~"]));
    }

    #[test]
    fn a_line_with_spaces_fits() {
        assert!(Small::fits(&["NO DA"]));
    }

    #[test]
    fn a_newline_does_not_fit() {
        assert!(!Small::fits(&["NO\nDA"]));
    }

    #[test]
    fn control_characters_either_side_of_printable_ascii_do_not_fit() {
        // 0x1F is just below ' ', 0x7F (DEL) just above '~'
        assert!(!Small::fits(&["\x1F"]));
        assert!(!Small::fits(&["\x7F"]));
    }

    #[test]
    fn a_non_ascii_character_does_not_fit() {
        // 4 characters, 5 bytes: short enough, but É isn't ASCII
        assert!(!Small::fits(&["CAFÉ"]));
    }

    #[test]
    fn a_non_printable_line_after_the_first_is_caught() {
        assert!(!Small::fits(&["AB", "A\tB"]));
    }

    #[test]
    fn a_message_for_the_hub75_fits_the_ili9341() {
        let message = ["NO DATA", "CHECK", "SERVER"];

        assert!(Hub75::fits(&message));
        assert!(Ili9341::fits(&message));
    }

    #[test]
    fn a_message_too_big_for_the_hub75_can_fit_the_ili9341() {
        // 11 columns, and 4 lines
        let too_wide = ["NETWORK ERR"];
        let too_tall = ["A", "B", "C", "D"];

        assert!(!Hub75::fits(&too_wide));
        assert!(Ili9341::fits(&too_wide));
        assert!(!Hub75::fits(&too_tall));
        assert!(Ili9341::fits(&too_tall));
    }

    #[test]
    fn fits_can_be_checked_at_compile_time() {
        // Evaluated by the compiler: a wrong answer fails the build, not the
        // test run
        const { assert!(Hub75::fits(&["NO DATA"])) };
        const { assert!(!Hub75::fits(&["NETWORK ERR"])) };
    }
}
