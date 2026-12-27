//! Timing log for responsiveness work (section 5 of the plan).
//!
//! The frontend installs a sink once at startup; without one, timings are
//! discarded. These are event-handler timings, not visible latency.

use std::fmt;
use std::sync::OnceLock;

type Sink = Box<dyn Fn(&str) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Installs the sink. Later calls are ignored.
pub fn set_sink(sink: impl Fn(&str) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(sink));
}

/// Whether [`stage`] would stop there.
pub fn staged(name: &str) -> bool {
    let chosen = std::env::var("OXIED_STAGE").unwrap_or_default();
    chosen.split('=').next() == Some(name)
}

/// For tests: stops the program at a point where that could do harm.
/// `OXIED_STAGE` has the name of the point, and with `=` a file after it: then
/// the thread makes this file and waits there, so that the power can go.
pub fn stage(name: &str) {
    static CHOSEN: OnceLock<Option<String>> = OnceLock::new();
    let chosen = CHOSEN.get_or_init(|| std::env::var("OXIED_STAGE").ok());
    let Some(chosen) = chosen else { return };
    match chosen.split_once('=') {
        None if chosen == name => std::process::abort(),
        Some((chosen, file)) if chosen == name => {
            let _ = std::fs::write(file, name);
            loop {
                std::thread::park();
            }
        }
        _ => {}
    }
}

pub fn enabled() -> bool {
    SINK.get().is_some()
}

pub fn log(args: fmt::Arguments<'_>) {
    if let Some(sink) = SINK.get() {
        sink(&args.to_string());
    }
}
