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
    /// How late or early the train is running.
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

    /// The grid: rows from top to bottom, each with its cells from left to
    /// right.
    pub fn cells(&self) -> &[[Cell; COLS]; ROWS] {
        &self.cells
    }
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
}
