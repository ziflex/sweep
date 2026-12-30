//! Seek by visual rows without measuring every path. A byte anchor in the
//! escaped text survives reflow, including a temporary undersized frame.
use super::{KeyEvent, Page, Sweep};
use crate::tui::{
    app::{Scroll, scroll_action},
    views,
};
use views::details::wrap;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::tui) struct Position {
    pub item: usize,
    byte: usize,
}

struct Rows<F> {
    len: usize,
    width: usize,
    height: usize,
    text: F,
}

impl<F: Fn(usize) -> String> Rows<F> {
    fn parts(&self, item: usize) -> impl DoubleEndedIterator<Item = (Position, String)> {
        let text = (self.text)(item);
        let mut byte = 0;
        wrap(&text, self.width)
            .into_iter()
            .map(|part| {
                let at = Position { item, byte };
                byte += part.len();
                (at, part)
            })
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn from(&self, pos: Position) -> impl Iterator<Item = (Position, String)> {
        (pos.item..self.len)
            .flat_map(move |i| self.parts(i))
            .skip_while(move |(at, part)| at.item == pos.item && at.byte + part.len() <= pos.byte)
    }

    fn before(&self, pos: Position, count: usize) -> Position {
        (0..self.len.min(pos.item + 1))
            .rev()
            .flat_map(|i| self.parts(i).rev())
            .filter(|(at, part)| at.item < pos.item || at.byte + part.len() <= pos.byte)
            .nth(count - 1)
            .map(|(at, _)| at)
            .unwrap_or_default()
    }

    fn end(&self) -> Position {
        self.before(
            Position {
                item: self.len,
                byte: 0,
            },
            self.height,
        )
    }

    fn seek(&self, pos: Position, action: Scroll) -> Position {
        let target = match action {
            Scroll::Home => return Position::default(),
            Scroll::End => return self.end(),
            Scroll::Up(n) => return self.before(pos, n),
            Scroll::Down(n) => match self.from(pos).nth(n) {
                Some((at, _)) => at,
                None => return self.end(),
            },
        };
        self.clamp_top(target)
    }

    fn clamp_top(&self, target: Position) -> Position {
        // A logical item occupies at least one row. Only inspect the tail
        // if there might be fewer than a screenful of rows left.
        if self.len.saturating_sub(target.item) < self.height {
            target.min(self.end())
        } else {
            target
        }
    }
}

impl Sweep {
    fn contents(&self) -> Option<&super::Contents> {
        self.preview.as_ref()?.contents.as_ref()
    }

    pub(in crate::tui) fn paged(&self) -> bool {
        matches!(self.page, Page::Report | Page::Blocked)
            || self.page == Page::Confirm && (self.skipped.is_some() || self.contents().is_some())
    }
    pub(in crate::tui) fn can_reduce(&self) -> bool {
        self.remaining.is_some()
    }
    pub(in crate::tui) fn skipped_count(&self) -> usize {
        self.skipped.as_ref().map_or(0, |s| s.groups.len())
    }
    pub(in crate::tui) fn page_len(&self) -> usize {
        self.lines.len()
            + match self.page {
                Page::Report => self.record.as_ref().map_or(0, |r| r.len()),
                Page::Blocked | Page::Confirm => {
                    self.blocked_groups
                        .as_ref()
                        .map_or(0, |b| b.summaries.len() + b.details_len())
                        + self.contents().map_or(0, |c| 1 + c.order.len())
                        + self
                            .skipped
                            .as_ref()
                            .map_or(0, |s| 1 + s.summaries.len() + s.details_len())
                }
                _ => 0,
            }
    }
    fn row_text(&self, mut i: usize) -> Option<String> {
        if self.page != Page::Confirm {
            if let Some(line) = self.lines.get(i) {
                return Some(line.clone());
            }
            i -= self.lines.len();
        }
        if self.page == Page::Report {
            return self.record.as_ref()?.entry(i);
        }
        if let Some(b) = &self.blocked_groups {
            if i < b.summaries.len() {
                return b.summary(i);
            }
            i -= b.summaries.len();
        }
        if let Some(s) = &self.skipped {
            if i == 0 {
                return Some(format!("Skipped groups · {}", s.groups.len()));
            }
            i -= 1;
            if i < s.summaries.len() {
                return s.summary(i);
            }
            i -= s.summaries.len();
        }
        // Summaries precede the reduced review. Long lists of individual
        // paths belong after the totals, included roots and warnings.
        if self.page == Page::Confirm {
            if i < self.lines.len() {
                return self.lines.get(i).cloned();
            }
            i -= self.lines.len();

            if let Some(contents) = self.contents() {
                if i == 0 {
                    return Some("Current contents · deletion order".into());
                }

                i -= 1;

                if let Some(&id) = contents.order.get(i) {
                    let path = super::path(&contents.scan, id);

                    return if contents.scan.node(id).special() == super::SpecialEvidence::Fifo {
                        Some(format!("named pipe  {path}"))
                    } else {
                        Some(path)
                    };
                }

                i -= contents.order.len();
            }
        }
        if let Some(b) = &self.blocked_groups {
            if i < b.details_len() {
                return b.detail(i);
            }
            i -= b.details_len();
        }
        self.skipped.as_ref()?.detail(i)
    }
    fn layout(&self, (width, height): (u16, u16)) -> Rows<impl Fn(usize) -> String + '_> {
        Rows {
            len: self.page_len(),
            width: views::manual_width(width),
            // The report keeps its guidance on the last body row.
            height: views::manual_height((width, height), self)
                .saturating_sub(usize::from(self.page == Page::Report))
                .max(1),
            text: |i| self.row_text(i).unwrap_or_default(),
        }
    }

    pub(in crate::tui) fn report_rows(&self, size: (u16, u16)) -> Vec<String> {
        let layout = self.layout(size);
        layout
            .from(self.report_top)
            .take(layout.height)
            .map(|(_, part)| part)
            .collect()
    }

    pub(super) fn reflow_report(&mut self, size: (u16, u16)) {
        if size.0 >= views::MIN_WIDTH && size.1 >= views::MIN_HEIGHT {
            let top = self.layout(size).clamp_top(self.report_anchor);
            self.report_top = top;
        }
    }

    pub(super) fn scroll_report(&mut self, size: (u16, u16), k: &KeyEvent) {
        if size.0 < views::MIN_WIDTH || size.1 < views::MIN_HEIGHT {
            return;
        }
        let next = {
            let layout = self.layout(size);
            scroll_action(k, layout.height).map(|action| layout.seek(self.report_top, action))
        };
        if let Some(top) = next {
            self.report_anchor = top;
            self.report_top = top;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_is_bounded_by_the_viewport() {
        let calls = std::cell::Cell::new(0);
        let mut rows = Rows {
            len: 1_000_000,
            width: 38,
            height: 5,
            text: |i| {
                calls.set(calls.get() + 1);
                format!("removed  /{i}/{}", "深/".repeat(80))
            },
        };
        let first = Position::default();
        let last = rows.seek(first, Scroll::End);
        assert_eq!(last.item, rows.len - 1);
        assert_eq!(rows.from(last).count(), rows.height);
        assert_eq!(rows.seek(last, Scroll::Down(1)), last);
        let prev = rows.seek(last, Scroll::Up(rows.height));
        assert!(prev < last);
        assert_eq!(rows.seek(prev, Scroll::Down(rows.height)), last);
        assert_eq!(rows.seek(prev, Scroll::Home), first);
        assert_eq!(rows.seek(first, Scroll::Up(1)), first);
        assert!(calls.get() <= 2 * rows.height);

        // An enlarged viewport fits one whole path per row. Reflow in
        // the middle needs no text and filling the tail costs one page.
        rows.width = 400;
        rows.height = 9;
        calls.set(0);
        let middle = Position {
            item: rows.len / 2,
            byte: 0,
        };
        assert_eq!(rows.clamp_top(middle), middle);
        assert_eq!(calls.get(), 0);
        let top = rows.clamp_top(last);
        assert_eq!(top.item, rows.len - rows.height);
        assert!(calls.get() <= rows.height);
        assert_eq!(rows.from(top).take(rows.height).count(), rows.height);
        assert!(calls.get() <= 2 * rows.height);
    }

    #[test]
    fn wrapped_rows_preserve_escaped_bytes_and_reflow() {
        let raw = [
            b"/a/".as_slice(),
            "日本語/".repeat(9).as_bytes(),
            b"q\xff\x1b[2J\t\n\\",
            "\u{202e}".as_bytes(),
        ]
        .concat();
        let escaped = crate::tui::text::display(&raw);
        assert!(escaped.contains("\\xff") && escaped.contains("\\x1b"));
        let mut rows = Rows {
            len: 3,
            width: 38,
            height: 2,
            text: |i| format!("{i} {escaped}"),
        };
        let all: Vec<_> = rows.from(Position::default()).collect();
        assert_eq!(
            all.iter()
                .map(|(_, part)| part.as_str())
                .collect::<String>(),
            format!("0 {escaped}1 {escaped}2 {escaped}")
        );
        let mut pos = Position::default();
        for (index, (at, _)) in all.iter().take(all.len() - 1).enumerate() {
            assert_eq!(pos, *at);
            if index > 0 {
                assert_eq!(rows.seek(pos, Scroll::Up(1)), all[index - 1].0);
            }
            pos = rows.seek(pos, Scroll::Down(1));
        }
        assert_eq!(pos, rows.end());
        let anchor = all[1].0;
        rows.width = 62;
        let wider = rows.from(anchor).next().unwrap();
        assert!(wider.0.byte <= anchor.byte && wider.0.byte + wider.1.len() > anchor.byte);
        rows.width = 38;
        assert_eq!(rows.from(anchor).next().unwrap(), all[1]);
    }
}
