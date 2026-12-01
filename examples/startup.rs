//! Startup benchmark: the time from `main` to a first frame, headless: the GPU device, the
//! renderer, the UI and the frame painted and read back, on the GPU and backend the app shell
//! would pick. On Windows it also prints the process's private memory after that frame. Run it
//! a few times: a first run after a reboot or a driver update also fills the driver's caches.
//!
//! `cargo run --release --example startup`

use std::time::Instant;

use plumeui::app::App;
use plumeui::ui::Ui;
use plumeui::Color;

struct Hello;

impl App for Hello {
    fn ui(&mut self, ui: &mut Ui) {
        ui.heading("Hello, plume");
        if ui.button("Click").clicked {
            println!("clicked");
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let image = plumeui::headless::render(&mut Hello, (800.0, 600.0), 1.0, Color::hex(0x1b1918))?;
    let elapsed = start.elapsed();
    print!("first frame ({}x{}) after {:.0} ms", image.width, image.height, elapsed.as_secs_f64() * 1000.0);
    #[cfg(windows)]
    print!(", {:.0} MB of private memory", private_bytes() as f64 / (1024.0 * 1024.0));
    println!();
    Ok(())
}

/// The process's private bytes (what Task Manager calls its memory), from `GetProcessMemoryInfo`.
#[cfg(windows)]
fn private_bytes() -> usize {
    /// `PROCESS_MEMORY_COUNTERS_EX`.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
    }
    let mut counters = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Counters::default() };
    // SAFETY: the current process's pseudo-handle, and a counters struct of the size it says.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok != 0 {
        counters.private_usage
    } else {
        0
    }
}
