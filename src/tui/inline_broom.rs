//! Transparent image overlays for the interactive Crossterm backend.
//! Only bundled artwork goes into the control string. The terminal session
//! owns placement and cleanup. No terminal queries or user-provided paths.

use super::{Theme, driver::GetEnv, views::BROOM_SIZE};
use ratatui::backend::WindowSize;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::crossterm::cursor::MoveTo;
use ratatui::layout::Rect;
use std::num::NonZeroU16;

// The middle line of each bundle has no padding. Adjacent lines add
// one pixel per side vertically (earlier) or horizontally (later).
const SQUARE: usize = 48;

#[derive(Debug)]
enum Emulator {
    Iterm { swapped_axes: bool },
    WezTerm,
}

impl Emulator {
    fn iterm(version: &str) -> Option<Self> {
        let mut parts = version.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next()?.parse::<u32>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
        let version = (major, minor, patch);

        // iTerm2 added Kitty graphics in 3.5.6. Through 3.6.4 its
        // KittyImageController assigned c to rows and r to columns.
        (version >= (3, 5, 6)).then_some(Self::Iterm {
            swapped_axes: version < (3, 6, 5),
        })
    }
}

// Scope placement and removal to this process, including on terminal exit.
fn image_id() -> u32 {
    0x5300_0000 | std::process::id()
}

pub(super) fn remove_overlay() -> String {
    format!("\x1b_Ga=d,d=I,i={},q=2;\x1b\\", image_id())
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
            "iTerm.app" => Emulator::iterm(getenv("TERM_PROGRAM_VERSION")?.to_str()?)?,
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

    pub(super) fn needs_removal(&self) -> bool {
        matches!(self.emulator, Emulator::Iterm { .. })
    }

    pub(super) fn place(&self, buf: &mut Buffer, area: Rect) {
        // Keep the actual themed cells visible through the image. A PNG
        // with the same RGB values can still look different on screen.
        for row in area.rows() {
            for x in row.left()..row.right() {
                let cell = &mut buf[(x, row.y)];
                cell.set_char(' ');
                cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
            }
        }

        let image = match self.emulator {
            // iTerm2's OSC 1337 replaces the backing cells. Kitty graphics
            // composites over them. Keep the cursor still and suppress replies.
            Emulator::Iterm { swapped_axes } => {
                let (cols, rows) = if swapped_axes {
                    (area.height, area.width)
                } else {
                    (area.width, area.height)
                };

                let id = image_id();
                format!(
                    "\x1b_Ga=T,f=100,i={id},p={id},c={cols},r={rows},C=1,q=2;{}\x1b\\",
                    self.data
                )
            }
            // WezTerm's OSC 1337 already composites over the cell background.
            Emulator::WezTerm => format!(
                "\x1b]1337;File=inline=1;width={};height={};preserveAspectRatio=0:{}\x07",
                area.width, area.height, self.data
            ),
        };

        // Crossterm prints changed cells in row order. Put the image after
        // the final cell, then leave the cursor exactly one cell past it.
        // Unchanged frames (including progress ticks) send no image data.
        let last = &mut buf[(area.right() - 1, area.bottom() - 1)];
        let symbol = format!(
            "{}{}{image}{}",
            last.symbol(),
            MoveTo(area.x, area.y),
            MoveTo(area.right(), area.bottom() - 1),
        );

        last.set_symbol(&symbol);
    }
}
