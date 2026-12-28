//! Observe the explorer's driver before the UI can discard stale events.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use sweep::platform::{Platform, Provider};
use sweep::scanner::{CancelToken, Engine};
use sweep::tui::driver::{Driver, DriverEnv, DriverEvent, ScanRequest, Scope, Start, VolumeOf};

pub fn spawn<P: Provider>(engine: Arc<Engine<P>>, lookup: VolumeOf) -> Driver {
    let env = DriverEnv {
        platform: Platform::Linux,
        home: "/fixture".into(),
        getenv: Arc::new(|_| None),
        read_file: Arc::new(|_, _| Ok(sweep::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| unreachable!()),
        volume_of: lookup,
        important_capacity: None,
    };
    Driver::spawn(engine, env).unwrap()
}

pub fn start(generation: u64, roots: &[&Path]) -> Start {
    Start {
        generation,
        confirmed_defaults: None,
        request: Arc::new(ScanRequest {
            scope: Scope::Paths(roots.iter().map(|p| p.to_path_buf()).collect()),
            exclude: Default::default(),
            exclude_raw: Vec::new(),
            cross_devices: false,
            probe: false,
        }),
        cancel: CancelToken::new(),
        abort: CancelToken::new(),
    }
}

pub fn next(driver: &Driver) -> DriverEvent {
    driver
        .events()
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
}
