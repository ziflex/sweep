//! Terminal input on its own thread, so the event loop can wait on input,
//! scanner events and query answers at once (`select!`) and sleep while
//! nothing happens. The thread waits in `poll` with a timeout only to notice
//! the stop flag; it is joined when the explorer exits. The channel is
//! bounded: a burst of key repeats applies back-pressure instead of growing
//! a queue.

use crossbeam_channel::{Receiver, bounded};
use ratatui::crossterm::event::{self, Event};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long `poll` waits before re-checking the stop flag.
const POLL: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub struct InputThread {
    pub events: Receiver<(Instant, Event)>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl InputThread {
    pub fn spawn() -> std::io::Result<InputThread> {
        let (tx, events) = bounded::<(Instant, Event)>(64);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let join = std::thread::Builder::new()
            .name("sweep-input".into())
            .spawn(move || {
                while !s.load(Ordering::SeqCst) {
                    match event::poll(POLL) {
                        Ok(true) => match event::read() {
                            Ok(ev) => {
                                if tx.send((Instant::now(), ev)).is_err() {
                                    return;
                                }
                            }
                            Err(_) => return,
                        },
                        Ok(false) => {}
                        Err(_) => return,
                    }
                }
            })?;
        Ok(InputThread {
            events,
            stop,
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
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
