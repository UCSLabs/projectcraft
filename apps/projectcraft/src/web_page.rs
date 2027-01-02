//! Opens a page of the project in the system's browser, by the system's own way.

use std::process::{Command, Stdio};

/// Only a secure page: what opens it would also open a file or start a program.
pub fn open(page: &str) -> std::io::Result<()> {
    if !page.starts_with("https://") || !page.bytes().all(|b| b.is_ascii_graphic() && b != b'"') {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    let mut child = command.arg(page).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // Waited for, so that it doesn't linger once it closes.
    std::thread::Builder::new().name("browser".into()).spawn(move || child.wait()).map(|_| ())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_secure_page_is_opened() {
        for bad in ["", "http://example.com/", "file:///etc/passwd", "https://a b", "https://a\"b", "-x", "calc.exe"] {
            assert!(super::open(bad).is_err(), "{bad}");
        }
    }
}
