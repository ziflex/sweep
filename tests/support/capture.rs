use super::Theme;
use ratatui::{buffer::Buffer, style::Modifier};

// Optional structured output for the documentation captures. No terminal
// emulation or reading from an actual home directory is involved.
pub(super) fn cells(name: &str, theme: Theme, b: &Buffer) {
    if name.is_empty() || std::env::var_os("SWEEP_CAPTURE_THEMES").is_none() {
        return;
    }
    let cells = b
        .content
        .iter()
        .map(|c| {
            (
                c.symbol(),
                c.fg.to_string(),
                c.bg.to_string(),
                c.modifier.contains(Modifier::BOLD),
                c.modifier.contains(Modifier::DIM),
                c.modifier.contains(Modifier::REVERSED),
            )
        })
        .collect::<Vec<_>>();
    println!(
        "FRAME {}",
        serde_json::to_string(&(name, format!("{theme:?}"), b.area.width, cells)).unwrap()
    );
}
