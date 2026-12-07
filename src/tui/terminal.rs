//! Terminal lifecycle. [`TerminalGuard`] switches the terminal into the
//! explorer's state (raw mode, alternate screen, hidden cursor, bracketed
//! paste) and restores exactly what it changed when dropped — on normal
//! return, on every error path and while unwinding from a panic. A panic
//! hook restores the terminal *before* the panic message is printed, so the
//! message is readable and the shell usable.
//!
//! Not recoverable: SIGKILL and SIGSTOP (the terminal stays in raw mode on
//! the alternate screen; `reset` or `stty sane` fixes it).

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, MoveTo, Show};
use ratatui::crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use std::io::{self, IsTerminal, Write};
use std::panic::PanicHookInfo;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type Hook = Box<dyn Fn(&PanicHookInfo<'_>) + Sync + Send + 'static>;

/// Owns the ratatui terminal while the explorer runs.
pub struct TerminalGuard<'a> {
    pub terminal: Terminal<CrosstermBackend<&'a mut dyn Write>>,
    raw: bool,
    alt: bool,
    hidden: bool,
    paste: bool,
    active: Arc<AtomicBool>,
    hook: Option<Arc<Hook>>,
}

impl std::fmt::Debug for TerminalGuard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalGuard")
            .field("raw", &self.raw)
            .field("alt", &self.alt)
            .finish_non_exhaustive()
    }
}

impl<'a> TerminalGuard<'a> {
    /// Prepares the terminal behind `out` (which must be the terminal the
    /// explorer draws on). If a step fails, the steps already taken are
    /// undone before the error is returned.
    pub fn enter(out: &'a mut dyn Write, active: Arc<AtomicBool>) -> io::Result<TerminalGuard<'a>> {
        let terminal = Terminal::new(CrosstermBackend::new(out))?;
        let mut g = TerminalGuard {
            terminal,
            raw: false,
            alt: false,
            hidden: false,
            paste: false,
            active,
            hook: None,
        };
        g.active.store(true, Ordering::SeqCst);
        g.install_hook();
        enable_raw_mode()?;
        g.raw = true;
        execute!(g.terminal.backend_mut(), EnterAlternateScreen)?;
        g.alt = true;
        execute!(g.terminal.backend_mut(), Hide)?;
        g.hidden = true;
        execute!(g.terminal.backend_mut(), EnableBracketedPaste)?;
        g.paste = true;
        // Not `Terminal::clear`: it asks the terminal for the cursor
        // position (DSR) and fails after a timeout where nobody answers.
        execute!(
            g.terminal.backend_mut(),
            Clear(ClearType::All),
            MoveTo(0, 0)
        )?;
        Ok(g)
    }

    fn install_hook(&mut self) {
        let prev: Arc<Hook> = Arc::new(std::panic::take_hook());
        let chained = prev.clone();
        let active = self.active.clone();
        std::panic::set_hook(Box::new(move |info| {
            if active.load(Ordering::SeqCst) {
                restore_terminal_best_effort();
            }
            chained(info);
        }));
        self.hook = Some(prev);
    }
}

impl Drop for TerminalGuard<'_> {
    fn drop(&mut self) {
        let b = self.terminal.backend_mut();
        if self.paste {
            let _ = execute!(b, DisableBracketedPaste);
        }
        if self.hidden {
            let _ = execute!(b, Show);
        }
        if self.alt {
            let _ = execute!(b, LeaveAlternateScreen);
        }
        let _ = b.flush();
        if self.raw {
            let _ = disable_raw_mode();
        }
        self.active.store(false, Ordering::SeqCst);
        // Hooks cannot be changed while panicking; the chained hook is
        // harmless once `active` is false.
        if !std::thread::panicking()
            && let Some(prev) = self.hook.take()
        {
            let ours = std::panic::take_hook();
            drop(ours); // releases the clone of `prev` it captured
            match Arc::try_unwrap(prev) {
                Ok(h) => std::panic::set_hook(h),
                Err(shared) => std::panic::set_hook(Box::new(move |i| shared(i))),
            }
        }
    }
}

/// Leaves raw mode and, when stderr is a terminal, the alternate screen,
/// shows the cursor and disables bracketed paste. For paths that cannot
/// reach the guard: the panic hook and a forced exit on a second signal.
/// Writes only to stderr, so it cannot deadlock on a stdout lock held by
/// the interrupted thread, and never emits escape sequences into a
/// redirected stream.
pub fn restore_terminal_best_effort() {
    let mut e = io::stderr();
    if e.is_terminal() {
        let _ = execute!(e, DisableBracketedPaste, Show, LeaveAlternateScreen);
    }
    let _ = disable_raw_mode();
}
