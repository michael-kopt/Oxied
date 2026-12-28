//! Oxied's Win32 frontend. Packaged as `ox.exe`.

// Release builds are GUI applications; debug builds keep a console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod chrome;
mod clipboard;
#[cfg(windows)]
mod dialog;
mod draw;
#[cfg(windows)]
mod explorer;
#[cfg(windows)]
mod file_dialog;
#[cfg(windows)]
mod files;
mod glyphs;
#[cfg(windows)]
mod goto;
mod icons;
mod ime;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod menu_bar;
#[cfg(windows)]
mod message;
#[cfg(windows)]
mod palette;
mod panel;
#[cfg(windows)]
mod skin;
#[cfg(windows)]
mod timing;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod viewport;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match app::run() {
        Ok(code) => std::process::ExitCode::from(code),
        Err(error) => {
            app::report_fatal(&error);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("oxied-windows only runs on Windows");
    std::process::exit(1);
}
