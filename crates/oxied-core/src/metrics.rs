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

pub fn enabled() -> bool {
    SINK.get().is_some()
}

pub fn log(args: fmt::Arguments<'_>) {
    if let Some(sink) = SINK.get() {
        sink(&args.to_string());
    }
}
