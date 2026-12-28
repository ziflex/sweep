//! Optional iTerm image protocol for the interactive Crossterm backend.
//! Only bundled artwork goes into the control string. No terminal queries,
//! user-provided paths or extra writes outside the normal session draw.

use super::{Theme, driver::GetEnv, views::BROOM_SIZE};
use ratatui::backend::WindowSize;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::crossterm::cursor::MoveTo;
use ratatui::layout::Rect;
use std::num::NonZeroU16;

// The middle line of each bundle has no padding. Adjacent lines add
// one pixel per side vertically (earlier) or horizontally (later).
const SQUARE: usize = 48;

#[derive(Debug, PartialEq, Eq)]
enum Emulator {
    Iterm,
    WezTerm,
}

#[derive(Debug)]
pub(super) struct Image {
    variants: &'static str,
    data: &'static str,
    emulator: Emulator,
}

impl Image {
    pub(super) fn detect(theme: Theme, getenv: &GetEnv) -> Option<Self> {
        let variants = match theme {
            Theme::Midnight => include_str!("../../assets/tui/broom-midnight.b64"),
            Theme::Paper => include_str!("../../assets/tui/broom-paper.b64"),
            Theme::Terminal | Theme::Mono => return None,
        };

        // TERM_PROGRAM can survive a multiplexer or a remote hop. Prefer
        // the ordinary cells whenever the connection is ambiguous.
        let emulator = match getenv("TERM_PROGRAM")?.to_str()? {
            "iTerm.app" => Emulator::Iterm,
            // WezTerm needs an empty background. Require a direct pane
            // before giving up the block underlay.
            "WezTerm" => {
                getenv("WEZTERM_PANE")?.to_str()?.parse::<u64>().ok()?;
                Emulator::WezTerm
            }
            _ => return None,
        };

        if !matches!(
            getenv("TERM")?.to_str()?,
            "xterm" | "xterm-256color" | "wezterm"
        ) || ["TMUX", "STY", "ZELLIJ", "SSH_TTY", "SSH_CONNECTION"]
            .iter()
            .any(|key| getenv(key).is_some())
        {
            return None;
        }

        Some(Self {
            variants,
            data: variants.lines().nth(SQUARE)?,
            emulator,
        })
    }

    /// Each PNG contains the same 96px square, padded by up to 48px
    /// per edge. Use the pixel dimensions from the normal TTY size read
    /// to keep the artwork square while filling the entire 10×5 grid.
    pub(super) fn fit(&mut self, window: WindowSize) {
        let WindowSize {
            columns_rows,
            pixels,
        } = window;

        let index = if columns_rows.area() == 0 || pixels.area() == 0 {
            SQUARE
        } else {
            let cell_width = f64::from(pixels.width) / f64::from(columns_rows.width);
            let cell_height = f64::from(pixels.height) / f64::from(columns_rows.height);
            let width = f64::from(BROOM_SIZE.width) * cell_width;
            let height = f64::from(BROOM_SIZE.height) * cell_height;
            let padding = SQUARE as f64 * (width - height) / width.min(height);
            SQUARE
                .saturating_add_signed(padding.round() as isize)
                .min(2 * SQUARE)
        };

        if let Some(data) = self.variants.lines().nth(index) {
            self.data = data;
        }
    }

    pub(super) fn place(&self, buf: &mut Buffer, area: Rect) {
        // iTerm2 replaces the cells, so the blocks can stay as a fallback.
        // WezTerm overlays the PNG on the existing glyphs.
        // Mark even blank corners for repaint when the image goes away.
        for row in area.rows() {
            for x in row.left()..row.right() {
                let cell = &mut buf[(x, row.y)];

                if self.emulator == Emulator::WezTerm {
                    cell.set_char(' ');
                }

                cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
            }
        }

        // Crossterm prints changed cells in row order. Put the image after
        // the final cell, then leave the cursor exactly one cell past it.
        // Unchanged frames (including progress ticks) send no image data.
        // Let the opaque PNG supply all padding. iTerm2 would otherwise
        // add its own unpainted insets and WezTerm can ignore the height.
        let last = &mut buf[(area.right() - 1, area.bottom() - 1)];
        let symbol = format!(
            "{}{}\x1b]1337;File=inline=1;width={};height={};preserveAspectRatio=0:{}\x07{}",
            last.symbol(),
            MoveTo(area.x, area.y),
            area.width,
            area.height,
            self.data,
            MoveTo(area.right(), area.bottom() - 1),
        );

        last.set_symbol(&symbol);
    }
}
