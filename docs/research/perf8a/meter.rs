// Appended only to a disposable copy of the binary entry point.
#[global_allocator]
static GLOBAL: &stats_alloc::StatsAlloc<std::alloc::System> = &stats_alloc::INSTRUMENTED_SYSTEM;

unsafe extern "C" {
    fn perf8a_sample(fd: std::ffi::c_int, live: u64, request: u8);
}

fn meter() {
    use std::io::Read;
    use std::os::fd::AsRawFd;

    let path = std::path::PathBuf::from(std::env::var_os("METER").expect("diagnostic path"));
    let mut input = std::fs::File::open(&path).expect("request file");
    let output = std::fs::File::create_new(path.with_extension("out")).expect("response file");

    std::thread::spawn(move || {
        let mut request = [0];

        loop {
            if input.read(&mut request).expect("read request") == 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            }

            let stats = GLOBAL.stats();
            let live = stats
                .bytes_allocated
                .saturating_sub(stats.bytes_deallocated);

            // SAFETY: native.c borrows this open descriptor for one synchronous
            // write sequence. It neither retains nor closes the descriptor.
            unsafe { perf8a_sample(output.as_raw_fd(), live as u64, request[0]) };
        }
    });
}
