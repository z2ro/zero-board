#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]
mod config;
mod core;
mod layout;
mod net;

#[cfg(windows)] mod clip;
#[cfg(windows)] mod ui;
#[cfg(windows)] mod win;

#[cfg(windows)]
fn main() { win::main() }

#[cfg(not(windows))]
fn main() { eprintln!("zero-board only runs on Windows; here it only builds for `cargo test`") }
