//! Divides text into rows. A row starts where a line does, or where the row
//! before it was full. Nothing here reads more than a little around the place
//! that is shown, however long the lines are.

use std::ops::Range;

use crate::encoding::{Encoding, boundary, decode};
use crate::pages::{Bytes, Miss};
use crate::tuning;

pub const TAB: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub start: u64,
    /// After the last character, before the line break.
    pub end: u64,
    /// Where the next row starts.
    pub next: u64,
    /// What is drawn; a tab is several spaces.
    pub text: String,
    /// The offset of each character of `text`. Empty when the bytes could
    /// not be read and `text` says why.
    pub cells: Vec<u64>,
    /// It ends with a line break.
    pub broke: bool,
}

impl Row {
    /// Whether a caret at this offset stands in this row.
    pub fn has(&self, caret: u64, len: u64) -> bool {
        let last = self.next == len && !self.broke;
        caret >= self.start && (caret < self.next || (last && caret == len))
    }

    /// The character that has this offset, or the end of the row.
    pub fn cell(&self, offset: u64) -> usize {
        if offset >= self.end {
            return self.cells.len();
        }
        let after = self.cells.partition_point(|&at| at <= offset);
        let Some(&at) = after.checked_sub(1).and_then(|i| self.cells.get(i)) else {
            return 0;
        };
        self.cells.partition_point(|&other| other < at)
    }

    /// Where the caret goes for this character.
    pub fn offset(&self, cell: usize, len: u64) -> u64 {
        match self.cells.get(cell) {
            Some(&at) => at,
            None if self.broke || self.next == len => self.end,
            // The offset after a full row belongs to the next one.
            None => self.cells.last().copied().unwrap_or(self.start),
        }
    }

    /// The characters in a range of bytes, one that is only partly in it too.
    pub fn span(&self, range: &Range<u64>) -> Range<usize> {
        if range.end <= self.start || range.start >= self.next || range.is_empty() {
            return 0..0;
        }
        let last = self.cell(range.end - 1);
        let end = match self.cells.get(last) {
            Some(at) => self.cells.partition_point(|other| other <= at),
            None => last,
        };
        self.cell(range.start.max(self.start))..end
    }

    /// The character at a column, or the end of the row.
    pub fn cell_at(&self, column: usize) -> usize {
        let mut after = 0;
        let within = self.text.chars().take_while(|&c| {
            after += width(c);
            after <= column
        });
        within.count()
    }

    /// Columns before this character.
    pub fn column(&self, cell: usize) -> usize {
        self.text.chars().take(cell).map(width).sum()
    }
}

/// Columns that a character takes: two for East Asian ones and pictures.
pub fn width(c: char) -> usize {
    match u32::from(c) {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// How the text of a file is divided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub encoding: Encoding,
    /// After the byte-order mark.
    pub start: u64,
    /// `Some` when lines wrap at this many columns.
    pub wrap: Option<usize>,
    /// Columns from one tab stop to the next.
    pub tab: usize,
}

impl Layout {
    pub fn plain(encoding: Encoding, start: u64) -> Self {
        Self {
            encoding,
            start,
            wrap: None,
            tab: TAB,
        }
    }

    fn columns(self) -> usize {
        self.wrap.map_or(tuning::get().row_characters, |columns| {
            columns.clamp(8, tuning::get().row_characters)
        })
    }

    fn unit(self) -> u64 {
        self.encoding.unit() as u64
    }

    fn align(self, pos: u64) -> u64 {
        let pos = pos.max(self.start);
        pos - (pos - self.start) % self.unit()
    }

    /// The row that starts at `start`.
    pub fn row(self, bytes: &dyn Bytes, start: u64) -> Result<Row, Miss> {
        // Four bytes a column are enough for every encoding.
        let most = self.columns() * 4 + 16;
        let mut count = most.min(512);
        loop {
            let (part, at_end) = match window(bytes, start, count) {
                Ok(found) => found,
                Err(Miss::Failed(reason)) => {
                    let next = bytes.edge_after(start).max(start);
                    return Ok(Row {
                        start,
                        end: next,
                        next,
                        text: format!("[These bytes cannot be read: {reason}]"),
                        cells: Vec::new(),
                        broke: false,
                    });
                }
                Err(pending) => return Err(pending),
            };
            if let Some(row) = self.lay(start, &part, at_end || count == most) {
                return Ok(row);
            }
            count = (count * 8).min(most);
        }
    }

    /// `None` when the row goes on after `bytes`.
    fn lay(self, start: u64, bytes: &[u8], at_end: bool) -> Option<Row> {
        let columns = self.columns();
        let (mut text, mut cells) = (String::new(), Vec::new());
        let (mut pos, mut column) = (0, 0);
        // After the last space: where a full row breaks.
        let mut space = None;
        let done = |text, cells, end: usize, next: usize, broke| {
            Some(Row {
                start,
                end: start + end as u64,
                next: start + next as u64,
                text,
                cells,
                broke,
            })
        };
        loop {
            let Some((c, n)) = decode(self.encoding, bytes, pos, at_end) else {
                return if at_end {
                    done(text, cells, pos, pos, false)
                } else {
                    None
                };
            };
            match c {
                '\n' => return done(text, cells, pos, pos + n, true),
                '\r' => {
                    let after = pos + n;
                    let feed = match decode(self.encoding, bytes, after, at_end) {
                        Some(('\n', m)) => m,
                        None if !at_end => return None,
                        _ => 0,
                    };
                    return done(text, cells, pos, after + feed, true);
                }
                _ => {}
            }
            let wide = if c == '\t' {
                (self.tab - column % self.tab).min((columns - column).max(1))
            } else {
                width(c)
            };
            // One space may stand past the edge, rather than start a row.
            if self.wrap.is_some() && c == ' ' && column == columns {
                text.push(c);
                cells.push(start + pos as u64);
                return done(text, cells, pos + n, pos + n, false);
            }
            if column + wide > columns {
                if let Some((chars, bytes, at)) = space
                    && !c.is_whitespace()
                {
                    text.truncate(bytes);
                    cells.truncate(chars);
                    pos = at;
                }
                return done(text, cells, pos, pos, false);
            }
            let offset = start + pos as u64;
            if c == '\t' {
                for _ in 0..wide {
                    text.push(' ');
                    cells.push(offset);
                }
            } else {
                text.push(if c.is_control() { '·' } else { c });
                cells.push(offset);
            }
            column += wide;
            pos += n;
            if self.wrap.is_some() && matches!(c, ' ' | '\t') {
                space = Some((cells.len(), text.len(), pos));
            }
        }
    }

    /// Start of the line that has `pos`. `false` when it is further back than
    /// this looks; the offset is then of no use.
    pub fn line_start(self, bytes: &dyn Bytes, pos: u64) -> Result<(u64, bool), Miss> {
        let unit = self.encoding.unit();
        let low = self.align(pos.saturating_sub(tuning::get().look_back));
        let mut high = pos;
        // The unit after `high`, needed to know the CR of a CRLF.
        let mut after = None;
        while high > low {
            let mut from = self.align(high.saturating_sub(4096)).max(low);
            let mut part = bytes.read(from, (high - from) as usize);
            // Where the stretch starts that has the byte before `high`.
            let mut edge = bytes.edge_before(high - 1).max(low);
            if self.align(edge) < edge {
                edge += 1;
            }
            if matches!(part, Err(Miss::Failed(_))) && from < edge && edge < high {
                from = edge;
                part = bytes.read(from, (high - from) as usize);
            }
            let part = match part {
                Ok(part) => part,
                // The text before it cannot be known: start anew after it, or
                // with it when `pos` is inside.
                Err(Miss::Failed(_)) if bytes.edge_after(high - 1) == high => {
                    return Ok((high, true));
                }
                Err(Miss::Failed(_)) => return Ok((edge.min(high), true)),
                Err(pending) => return Err(pending),
            };
            for at in (0..part.len() / unit).rev().map(|i| i * unit) {
                let value = self.encoding.unit_at(&part, at);
                let end = from + (at + unit) as u64;
                match value {
                    Some(0x0A) => return Ok((end, true)),
                    Some(0x0D) => {
                        let next = if end == pos {
                            match bytes.read(end, unit) {
                                Ok(next) => self.encoding.unit_at(&next, 0),
                                Err(Miss::Failed(_)) => None,
                                Err(pending) => return Err(pending),
                            }
                        } else {
                            after
                        };
                        if next != Some(0x0A) {
                            return Ok((end, true));
                        }
                    }
                    _ => {}
                }
                after = value;
            }
            high = from;
        }
        Ok((low, low == self.start))
    }

    /// Start of the character that has `pos`.
    pub fn character(self, bytes: &dyn Bytes, pos: u64) -> Result<u64, Miss> {
        let pos = self.align(pos.min(bytes.len()));
        if self.encoding.is_double() {
            return self.paired(bytes, pos);
        }
        let unit = self.encoding.unit();
        let most = 4 - unit;
        let low = self.align(pos.saturating_sub(most as u64));
        let Ok((part, at_end)) = known(window(bytes, low, 8))? else {
            return Ok(pos);
        };
        let ahead = (pos - low) as usize;
        for back in (unit..=ahead).step_by(unit) {
            match decode(self.encoding, &part, ahead - back, at_end) {
                Some((_, n)) if n > back => return Ok(pos - back as u64),
                _ => {}
            }
        }
        Ok(pos)
    }

    /// The same where a byte alone does not tell whether it starts one: from
    /// the last place before it where one does for sure.
    fn paired(self, bytes: &dyn Bytes, pos: u64) -> Result<u64, Miss> {
        let mut back = 64;
        loop {
            // So far back it hardly matters, but it should be the same place
            // for everything near.
            let far = back >= tuning::get().look_back;
            let low = match far {
                true => (pos - pos % tuning::get().look_back).max(self.start),
                false => pos.saturating_sub(back).max(self.start),
            };
            let count = (pos - low) as usize;
            let Ok((part, at_end)) = known(window(bytes, low, count + 8))? else {
                return Ok(pos);
            };
            let count = count.min(part.len());
            let sure = boundary(self.encoding, &part[..count]);
            let Some(mut at) = sure.or((far || low == self.start).then_some(0)) else {
                back *= 8;
                continue;
            };
            while let Some((_, n)) = decode(self.encoding, &part, at, at_end) {
                if at + n > count {
                    break;
                }
                at += n;
            }
            return Ok(low + at as u64);
        }
    }

    /// The caret one character on; a CRLF counts as one.
    pub fn after(self, bytes: &dyn Bytes, pos: u64) -> Result<u64, Miss> {
        let pos = self.character(bytes, pos)?;
        let one = (pos + self.unit()).min(bytes.len());
        let Ok((part, at_end)) = known(window(bytes, pos, 8))? else {
            return Ok(one);
        };
        let Some((c, n)) = decode(self.encoding, &part, 0, at_end) else {
            return Ok(one);
        };
        let feed = match decode(self.encoding, &part, n, at_end) {
            Some(('\n', feed)) if c == '\r' => feed,
            _ => 0,
        };
        Ok(pos + (n + feed) as u64)
    }

    /// The caret one character back.
    pub fn before(self, bytes: &dyn Bytes, pos: u64) -> Result<u64, Miss> {
        let inside = self.character(bytes, pos)?;
        if inside < pos {
            return Ok(inside);
        }
        if pos <= self.start {
            return Ok(self.start);
        }
        let one = self.character(bytes, pos - 1)?;
        if one > self.start {
            let two = one - self.unit();
            if self.after(bytes, two)? == pos && self.character(bytes, two)? == two {
                return Ok(two);
            }
        }
        Ok(one)
    }

    /// Start of the row that has `pos`.
    pub fn row_at(self, bytes: &dyn Bytes, pos: u64) -> Result<u64, Miss> {
        let pos = self.align(pos.min(bytes.len()));
        let (mut at, known) = self.line_start(bytes, pos)?;
        if !known {
            return self.character(bytes, pos);
        }
        loop {
            let row = self.row(bytes, at)?;
            if row.next > pos || row.next == at || (row.next == bytes.len() && !row.broke) {
                return Ok(at);
            }
            at = row.next;
        }
    }

    pub fn next_row(self, bytes: &dyn Bytes, at: u64) -> Result<Option<u64>, Miss> {
        let row = self.row(bytes, at)?;
        let more = row.next > at && (row.next < bytes.len() || row.broke);
        Ok(more.then_some(row.next))
    }

    /// The row `count` rows before the one at `at`, or the first.
    pub fn back(self, bytes: &dyn Bytes, mut at: u64, mut count: u64) -> Result<u64, Miss> {
        while count > 0 && at > self.start {
            let (mut row, known) = self.line_start(bytes, self.align(at - 1))?;
            if !known {
                let back = at.saturating_sub(self.columns() as u64 * self.unit());
                at = self.character(bytes, back)?;
                count -= 1;
                continue;
            }
            // All rows of the line, so that a long one is laid out only once.
            let mut starts = vec![row];
            loop {
                let next = self.row(bytes, row)?.next;
                if next >= at || next == row {
                    break;
                }
                starts.push(next);
                row = next;
            }
            let up = count.min(starts.len() as u64);
            at = starts[starts.len() - up as usize];
            count -= up;
        }
        Ok(at)
    }
}

type Window = (Vec<u8>, bool);

/// Bytes at `start`, and whether nothing readable follows them.
fn window(bytes: &dyn Bytes, start: u64, count: usize) -> Result<Window, Miss> {
    match bytes.read(start, count) {
        Ok(part) => {
            let at_end = start + part.len() as u64 >= bytes.len();
            Ok((part, at_end))
        }
        Err(Miss::Failed(reason)) => {
            let edge = (bytes.edge_after(start) - start) as usize;
            if edge == 0 || edge >= count {
                return Err(Miss::Failed(reason));
            }
            Ok((bytes.read(start, edge)?, true))
        }
        Err(miss) => Err(miss),
    }
}

/// Passes on only that something has to be read first.
fn known(found: Result<Window, Miss>) -> Result<Result<Window, ()>, Miss> {
    match found {
        Ok(window) => Ok(Ok(window)),
        Err(Miss::Failed(_)) => Ok(Err(())),
        Err(pending) => Err(pending),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::PAGE;

    /// Bytes in memory, one page of which may be unreadable.
    struct Known(Vec<u8>, Option<u64>);

    impl Bytes for Known {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read(&self, start: u64, count: usize) -> Result<Vec<u8>, Miss> {
            let end = (start + count as u64).min(self.len());
            if let Some(bad) = self.1
                && start < end
                && (start / PAGE as u64..=(end - 1) / PAGE as u64).contains(&bad)
            {
                return Err(Miss::Failed("bad".into()));
            }
            Ok(self.0[start.min(end) as usize..end as usize].to_vec())
        }
    }

    fn layout(encoding: Encoding, start: u64, wrap: Option<usize>) -> Layout {
        Layout {
            encoding,
            start,
            wrap,
            tab: TAB,
        }
    }

    /// All rows, checked against walking back and against every offset.
    fn rows(bytes: &Known, layout: Layout) -> Vec<Row> {
        let mut all = vec![layout.row(bytes, layout.start).unwrap()];
        while let Some(next) = layout.next_row(bytes, all.last().unwrap().start).unwrap() {
            all.push(layout.row(bytes, next).unwrap());
        }
        for pair in all.windows(2) {
            let back = layout.back(bytes, pair[1].start, 1).unwrap();
            assert_eq!(back, pair[0].start);
        }
        for (i, row) in all.iter().enumerate() {
            let first = layout.back(bytes, row.start, i as u64).unwrap();
            assert_eq!(first, layout.start);
        }
        for pos in (layout.start..=bytes.len()).step_by(layout.encoding.unit()) {
            let owner = all.iter().find(|row| row.has(pos, bytes.len())).unwrap();
            assert_eq!(layout.row_at(bytes, pos).unwrap(), owner.start, "at {pos}");
        }
        all
    }

    fn texts(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.text.as_str()).collect()
    }

    #[test]
    fn lines_end_with_any_break_and_a_last_empty_one_shows() {
        let bytes = Known(b"one\r\ntwo\rthree\n\nend\n".to_vec(), None);
        let all = rows(&bytes, layout(Encoding::Utf8, 0, None));
        assert_eq!(texts(&all), ["one", "two", "three", "", "end", ""]);
        assert_eq!((all[0].end, all[0].next), (3, 5));
        assert_eq!(all[5].start, bytes.len());
    }

    #[test]
    fn long_lines_wrap_after_a_space_or_where_they_must() {
        let bytes = Known(b"some words here\nabcdefghijkl mn".to_vec(), None);
        let all = rows(&bytes, layout(Encoding::Utf8, 0, Some(10)));
        assert_eq!(texts(&all), ["some words ", "here", "abcdefghij", "kl mn"]);
    }

    #[test]
    fn wide_characters_and_tabs_take_their_columns() {
        let bytes = Known("a\tb\n漢字漢字漢\n".into(), None);
        let all = rows(&bytes, layout(Encoding::Utf8, 0, Some(8)));
        assert_eq!(texts(&all), ["a   b", "漢字漢字", "漢", ""]);
        assert_eq!(all[0].cells, [0, 1, 1, 1, 2]);
        assert_eq!(all[1].column(3), 6);
    }

    #[test]
    fn a_mark_is_not_shown_and_utf16_keeps_to_its_units() {
        let mut text = vec![0xFF, 0xFE];
        text.extend("a😀\r\nb".encode_utf16().flat_map(u16::to_le_bytes));
        let bytes = Known(text, None);
        let layout = layout(Encoding::Utf16Le, 2, None);
        let all = rows(&bytes, layout);
        assert_eq!(texts(&all), ["a😀", "b"]);
        assert_eq!(layout.character(&bytes, 6).unwrap(), 4);
        assert_eq!(layout.after(&bytes, 4).unwrap(), 8);
        assert_eq!(layout.after(&bytes, 8).unwrap(), 12);
        assert_eq!(layout.before(&bytes, 12).unwrap(), 8);
        assert_eq!(layout.before(&bytes, 8).unwrap(), 4);
        assert_eq!(layout.before(&bytes, 2).unwrap(), 2);
    }

    #[test]
    fn the_caret_steps_over_whole_characters() {
        let text = "a€\r\n\r\n😀\n\n";
        let bytes = Known(text.into(), None);
        let layout = layout(Encoding::Utf8, 0, None);
        let stops = [0, 1, 4, 6, 8, 12, 13, 14];
        for pair in stops.windows(2) {
            assert_eq!(layout.after(&bytes, pair[0]).unwrap(), pair[1]);
            assert_eq!(layout.before(&bytes, pair[1]).unwrap(), pair[0]);
        }
        assert_eq!(layout.after(&bytes, 14).unwrap(), 14);
        assert_eq!(layout.before(&bytes, 3).unwrap(), 1);
    }

    #[test]
    fn a_line_longer_than_memory_should_hold_shows_in_pieces() {
        let bytes = Known(vec![b'x'; 5 * PAGE], None);
        let layout = layout(Encoding::Utf8, 0, None);
        let far = 4 * PAGE as u64 + 123;
        assert_eq!(layout.row_at(&bytes, far).unwrap(), far);
        let row = layout.row(&bytes, far).unwrap();
        assert_eq!(
            (row.cells.len(), row.next),
            (
                tuning::get().row_characters,
                far + tuning::get().row_characters as u64
            )
        );
        let back = layout.back(&bytes, far, 2).unwrap();
        assert_eq!(back, far - 2 * tuning::get().row_characters as u64);
    }

    #[test]
    fn unreadable_bytes_are_a_row_that_says_so() {
        let page = PAGE as u64;
        let mut text = b"line\n".repeat(3 * PAGE / 5);
        text.truncate(3 * PAGE);
        let bytes = Known(text, Some(1));
        let layout = layout(Encoding::Utf8, 0, None);
        let row = layout.row(&bytes, page).unwrap();
        assert!(row.text.contains("bad") && row.cells.is_empty());
        assert_eq!((row.start, row.next), (page, 2 * page));
        assert_eq!(layout.row_at(&bytes, page + 77).unwrap(), page);
        assert_eq!(layout.back(&bytes, 2 * page, 1).unwrap(), page);
        let last = layout.back(&bytes, page, 1).unwrap();
        assert_eq!(layout.next_row(&bytes, last).unwrap(), Some(page));
    }

    #[test]
    fn a_selection_covers_whole_characters() {
        let bytes = Known("a€b\tc".into(), None);
        let row = layout(Encoding::Utf8, 0, None).row(&bytes, 0).unwrap();
        assert_eq!(row.span(&(2..3)), 1..2);
        assert_eq!(row.span(&(4..6)), 2..4);
        assert_eq!(row.span(&(0..7)), 0..5);
        assert_eq!(row.span(&(3..3)), 0..0);
        assert_eq!((row.cell(5), row.cell(6), row.cell(7)), (3, 4, 5));
    }
}
