//! Runs one part of the desktop reader many times and prints this process's private bytes as it goes, to find what
//! grows: `cargo run --release --example leak-probe -- <front|desktops|media|notes|read> [rounds]`.

#[cfg(windows)]
fn private_kb() -> u64 {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb) };
    c.PrivateUsage as u64 / 1024
}

#[cfg(windows)]
fn main() {
    let mut a = std::env::args().skip(1);
    let part = a.next().unwrap_or_else(|| "read".into());
    let rounds: usize = a.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    island_platform::win::probe(&part, 50); // warm up caches
    let start = private_kb();
    println!("{part}: {start} KB after warm-up");
    for r in 1..=rounds {
        island_platform::win::probe(&part, 200);
        println!("  {:>5} calls: {} KB (+{})", r * 200, private_kb(), private_kb() as i64 - start as i64);
    }
}

#[cfg(not(windows))]
fn main() {}
