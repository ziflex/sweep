//! Terminal input on its own thread, so the event loop can wait on input,
//! scanner events and query answers at once (`select!`) and sleep while
//! nothing happens. The thread waits in `poll` with a timeout only to notice
//! the stop flag. The channel is bounded: a burst of key repeats applies
//! back-pressure instead of growing a queue.
//!
//! The explorer stops the thread before it restores the terminal, but waits
//! for it only up to [`STOP_WAIT`]. A successful `poll` does not promise that
//! `read` returns: crossterm reads the terminal again, without a timeout,
//! after part of an escape sequence, and on macOS a key typed without a
//! newline stops being readable once the panic hook has restored line mode.
//! A thread still blocked then is left behind and ends with the process.

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded};
use ratatui::crossterm::event::{self, Event};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long `poll` waits before re-checking the stop flag.
const POLL: Duration = Duration::from_millis(200);

/// How long the owner waits for the thread to end: several `poll` timeouts,
/// so only a thread blocked in `read` (or a stalled machine) exceeds it.
const STOP_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct InputThread {
    pub events: Receiver<(Instant, Event)>,
    stop: Arc<AtomicBool>,
    /// Disconnects once the thread has read its last event.
    exited: Receiver<()>,
    join: Option<JoinHandle<()>>,
}

impl InputThread {
    pub fn spawn() -> io::Result<InputThread> {
        InputThread::spawn_with(next_event)
    }

    /// An input thread reading from `next` (see [`next_event`]), so tests
    /// can block it as a terminal would.
    fn spawn_with(
        mut next: impl FnMut() -> io::Result<Option<Event>> + Send + 'static,
    ) -> io::Result<InputThread> {
        let (tx, events) = bounded::<(Instant, Event)>(64);
        let (alive, exited) = bounded::<()>(0);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let join = std::thread::Builder::new()
            .name("sweep-input".into())
            .spawn(move || {
                let _alive = alive; // dropped when the thread ends

                while !s.load(Ordering::SeqCst) {
                    let Ok(event) = next() else { return };

                    if let Some(ev) = event
                        && tx.send((Instant::now(), ev)).is_err()
                    {
                        return;
                    }
                }
            })?;
        Ok(InputThread {
            events,
            stop,
            exited,
            join: Some(join),
        })
    }
}

impl Drop for InputThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Dropping the receiver unblocks a sender waiting on a full channel.
        drop(std::mem::replace(
            &mut self.events,
            crossbeam_channel::never(),
        ));

        // Never join a thread that may be blocked in `read`: nothing but
        // another key would end it. Dropping its handle detaches it.
        if self.exited.recv_timeout(STOP_WAIT) == Err(RecvTimeoutError::Timeout) {
            return;
        }

        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// The next terminal event, or `None` if none arrived within [`POLL`].
fn next_event() -> io::Result<Option<Event>> {
    if event::poll(POLL)? {
        event::read().map(Some)
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    const LONG: Duration = Duration::from_secs(30);

    fn key(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
    }

    /// Drops `input` on another thread; disconnects once the drop returned.
    fn dropped(input: InputThread) -> Receiver<()> {
        let (alive, done) = bounded::<()>(0);
        std::thread::spawn(move || {
            drop(input);
            drop(alive);
        });
        done
    }

    fn ended(r: &Receiver<()>) -> bool {
        r.recv_timeout(LONG) == Err(RecvTimeoutError::Disconnected)
    }

    #[test]
    fn a_thread_blocked_in_a_read_does_not_hold_up_shutdown() {
        // What a panic on the terminal thread leaves behind: `poll` saw a
        // key, line mode came back, and `read` waits for a newline.
        let (entered, blocked) = bounded::<()>(0);
        let (newline, gate) = bounded::<()>(0);
        let input = InputThread::spawn_with(move || {
            let _ = entered.send(());
            let _ = gate.recv();
            Ok(None)
        })
        .unwrap();
        let exited = input.exited.clone();
        blocked.recv_timeout(LONG).unwrap();

        assert!(
            ended(&dropped(input)),
            "shutdown waits for a blocked terminal read"
        );
        assert_eq!(
            exited.try_recv(),
            Err(crossbeam_channel::TryRecvError::Empty),
            "the read was still blocked"
        );

        // The abandoned thread reads nothing more once its read returns.
        drop(newline);
        assert!(ended(&exited));
    }

    #[test]
    fn shutdown_joins_a_responsive_thread() {
        let (typed, keys) = bounded::<Event>(1);
        // Polls far more often than the terminal does, so a loaded machine
        // stays well within `STOP_WAIT`.
        let input =
            InputThread::spawn_with(move || Ok(keys.recv_timeout(Duration::from_millis(1)).ok()))
                .unwrap();
        let exited = input.exited.clone();
        typed.send(key('j')).unwrap();
        assert_eq!(input.events.recv_timeout(LONG).unwrap().1, key('j'));

        drop(input);

        // Ended before the drop returned, so before the terminal is restored.
        assert_eq!(
            exited.try_recv(),
            Err(crossbeam_channel::TryRecvError::Disconnected)
        );
    }
}
