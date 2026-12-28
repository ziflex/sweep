//! Optional iTerm image protocol for the interactive Crossterm backend.
//! Only bundled artwork goes into the control string. No terminal queries,
//! user-provided paths or extra writes outside the normal session draw.

use super::{Theme, driver::GetEnv};
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::crossterm::cursor::MoveTo;
use ratatui::layout::Rect;
use std::num::NonZeroU16;

#[derive(Debug, PartialEq, Eq)]
enum Emulator {
    Iterm,
    WezTerm,
}

#[derive(Debug)]
pub(super) struct Image {
    data: String,
    emulator: Emulator,
}

impl Image {
    pub(super) fn detect(theme: Theme, getenv: &GetEnv) -> Option<Self> {
        let png: &[u8] = match theme {
            Theme::Midnight => {
                include_bytes!("../../assets/brand/exports/icons/sweep-broom-on-dark-96px.png")
            }
            Theme::Paper => {
                include_bytes!("../../assets/brand/exports/icons/sweep-broom-on-light-96px.png")
            }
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
            data: crate::report::base64(png),
            emulator,
        })
    }

    pub(super) fn place(&self, buf: &mut Buffer, area: Rect) {
        // iTerm2 replaces the cells, so the blocks can stay as a fallback.
        // WezTerm overlays the transparent PNG on the existing glyphs.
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
        // WezTerm ignores the height when preserving aspect. Constrain
        // both dimensions so the image stays in the checked rectangle.
        let preserve_aspect = u8::from(self.emulator == Emulator::Iterm);
        let last = &mut buf[(area.right() - 1, area.bottom() - 1)];
        let symbol = format!(
            "{}{}\x1b]1337;File=inline=1;width={};height={};preserveAspectRatio={preserve_aspect}:{}\x07{}",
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
