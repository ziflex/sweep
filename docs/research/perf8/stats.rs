#[global_allocator]
static GLOBAL: &stats_alloc::StatsAlloc<std::alloc::System> = &stats_alloc::INSTRUMENTED_SYSTEM;

fn meter() {
    use std::io::Write;
    let mut out = std::fs::File::create_new(std::env::var_os("METER").unwrap()).unwrap();
    std::thread::spawn(move || {
        loop {
            let s = GLOBAL.stats();
            let live = s.bytes_allocated.saturating_sub(s.bytes_deallocated);
            out.write_all(&(live as u64).to_le_bytes()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
}
