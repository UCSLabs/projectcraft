//! ProjectCraft in the browser: the desktop app's window through eframe's web runner. Built and
//! zipped by `packaging/web/package.sh`; hosting and what differs: `packaging/web/README.md`.
//!
//! A page has no disk. A file the person picks or drops is put in the page's memory
//! (`projectcraft_engine::disk`) and opened from there by its path; one the program saves or exports
//! is handed to the browser as a download. Nothing is sent anywhere.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("projectcraft-web runs in a browser: build it with `bash packaging/web/package.sh`");
}
