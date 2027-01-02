//! Which kind of copy of ProjectCraft this is, told from where it runs.

use std::path::Path;

/// In fixed words, for the diagnostics.
pub fn kind() -> &'static str {
    let exe = std::env::current_exe().unwrap_or_default();
    let set = |name: &str| std::env::var_os(name).is_some();
    of(std::env::consts::OS, &exe, set("APPIMAGE") && set("APPDIR"), set("FLATPAK_ID"))
}

fn of(os: &str, exe: &Path, appimage: bool, flatpak: bool) -> &'static str {
    let within = |folder: &str| exe.components().any(|c| c.as_os_str().eq_ignore_ascii_case(folder));
    match os {
        "windows" if within("Program Files") || within("Program Files (x86)") => "installer",
        "macos" if within("Contents") => "app",
        "linux" if flatpak => "Flatpak",
        "linux" if appimage => "AppImage",
        "linux" if exe.starts_with("/usr/bin") => "package",
        _ if within("target") => "built from source",
        _ => "portable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_known_by_its_place() {
        for (os, exe, appimage, flatpak, kind) in [
            ("linux", "/tmp/.mount_x/usr/bin/projectcraft", true, false, "AppImage"),
            ("linux", "/app/bin/projectcraft", false, true, "Flatpak"),
            ("linux", "/usr/bin/projectcraft", false, false, "package"),
            ("linux", "/home/me/projectcraft/projectcraft", false, false, "portable"),
            ("linux", "/home/me/x/target/release/projectcraft", false, false, "built from source"),
            ("macos", "/Applications/ProjectCraft.app/Contents/MacOS/projectcraft", false, false, "app"),
            ("windows", "C:/Program Files/ProjectCraft/projectcraft.exe", false, false, "installer"),
            ("windows", "D:/tools/projectcraft.exe", false, false, "portable"),
            ("freebsd", "/usr/local/bin/projectcraft", false, false, "portable"),
        ] {
            assert_eq!(of(os, Path::new(exe), appimage, flatpak), kind, "{os} {exe}");
        }
    }
}
