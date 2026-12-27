//! Timings for section 5 of the plan. `OXIED_TIMINGS` names a file that gets
//! one line per event; without it nothing is measured or written. They end
//! when the window has painted; what the display adds is not in them.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

use oxied_core::metrics;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub fn start() {
    let Some(path) = std::env::var_os("OXIED_TIMINGS") else {
        return;
    };
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
        let file = Mutex::new(file);
        metrics::set_sink(move |line| {
            if let Ok(mut file) = file.lock() {
                let _ = file.write_all(format!("{line}\n").as_bytes());
            }
        });
    }
}

/// Notes how long after the start of the process something happened.
pub fn since_launch(event: &str) {
    if metrics::enabled()
        && let Some(ms) = process_age()
    {
        metrics::log(format_args!("{event} ms={ms:.1}"));
    }
}

fn process_age() -> Option<f64> {
    let mut created = FILETIME::default();
    let mut unused = [FILETIME::default(); 3];
    let [exit, kernel, user] = &mut unused;
    // SAFETY: out-parameters, for the handle that stands for this process.
    let now = unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, exit, kernel, user).ok()?;
        GetSystemTimePreciseAsFileTime()
    };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // A tick is 100 ns.
    Some(ticks(now).saturating_sub(ticks(created)) as f64 / 10_000.0)
}
