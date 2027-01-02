//! Which kind of copy of ProjectCraft this is, told from where it runs, and so whether it can install a new
//! version itself; and the organisation's switch for updates.

use std::path::{Path, PathBuf};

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
        _ if within("target") => BUILT,
        _ => "portable",
    }
}

const BUILT: &str = "built from source";

/// A copy that never asks about updates or checks by itself.
pub fn is_development() -> bool {
    cfg!(debug_assertions) || kind() == BUILT
}

/// How a copy that installs new versions itself is replaced. All others are only told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// By Windows Installer.
    Msi,
    /// The file is replaced, in a folder that can be written to.
    AppImage(PathBuf),
}

impl Way {
    pub fn of_this_copy() -> Option<Way> {
        let exe = std::env::current_exe().ok()?;
        if cfg!(windows) {
            // The place the installer says it put it; a portable copy has none.
            let path = registry(r"HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\projectcraft.exe", None, "REG_SZ")?;
            return path.eq_ignore_ascii_case(exe.to_str()?).then_some(Way::Msi);
        }
        let (image, mounted) = (std::env::var_os("APPIMAGE")?, std::env::var_os("APPDIR")?);
        if !cfg!(target_os = "linux") || std::env::var_os("FLATPAK_ID").is_some() {
            return None;
        }
        let image = appimage(Path::new(&image), Path::new(&mounted), &exe)?;
        is_writable(image.parent()?).then_some(Way::AppImage(image))
    }

    /// What the name of its file in a release ends in.
    pub fn ending(&self) -> Option<&'static str> {
        Some(match (self, std::env::consts::ARCH) {
            (Way::Msi, "x86_64") => "windows-x64.msi",
            (Way::Msi, "x86") => "windows-x86.msi",
            (Way::Msi, "aarch64") => "windows-arm64.msi",
            (Way::AppImage(_), "x86_64") => "linux-x86_64.AppImage",
            (Way::AppImage(_), "aarch64") => "linux-aarch64.AppImage",
            _ => return None,
        })
    }
}

/// The AppImage this program runs from, itself and not a link to it.
fn appimage(image: &Path, mounted: &Path, exe: &Path) -> Option<PathBuf> {
    let from_it = mounted.is_absolute() && exe.starts_with(mounted) && image.is_absolute() && image.extension()? == "AppImage";
    image.canonicalize().ok().filter(|p| from_it && p.is_file())
}

/// Tried, as permissions alone don't tell.
fn is_writable(folder: &Path) -> bool {
    let probe = folder.join(format!(".projectcraft-write-test-{}", std::process::id()));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok_and(|f| {
        drop(f);
        std::fs::remove_file(&probe).is_ok()
    })
}

/// Whether the organisation switched updates off for everyone on this computer.
pub fn updates_are_off() -> bool {
    if cfg!(windows) {
        return registry(r"HKLM\Software\Policies\ProjectCraft", Some("DisableAutomaticUpdates"), "REG_DWORD").is_some_and(|v| v != "0x0");
    }
    let file = if cfg!(target_os = "macos") {
        "/Library/Application Support/ProjectCraft/no-automatic-updates"
    } else {
        "/etc/projectcraft/no-automatic-updates"
    };
    Path::new(file).exists()
}

/// A value of the registry (`None`: the key's own), asked of Windows' own `reg.exe`.
/// lean: a program started for each; the `winreg` crate if more is ever needed.
fn registry(key: &str, name: Option<&str>, kind: &str) -> Option<String> {
    let mut command = std::process::Command::new(system32("reg.exe"));
    command.args(["query", key]);
    match name {
        Some(name) => command.args(["/v", name]),
        None => command.arg("/ve"),
    };
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    let said = command.stdin(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
    value_in(&String::from_utf8_lossy(&said.stdout), kind)
}

/// `    <name>    <kind>    <value>`, whatever language the rest is in.
fn value_in(said: &str, kind: &str) -> Option<String> {
    said.lines().find_map(|l| l.split_once(&format!("    {kind}    "))).map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// A program of Windows' own, never one found on the `PATH`.
pub fn system32(program: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|r| r.is_absolute()).unwrap_or_else(|| r"C:\Windows".into());
    root.join("System32").join(program)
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

    #[cfg(unix)]
    #[test]
    fn an_appimage_is_the_file_it_runs_from() {
        let dir = std::env::temp_dir().join(format!("projectcraft-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let (file, link) = (dir.join("P.AppImage"), dir.join("link.AppImage"));
        std::fs::write(&file, "").unwrap();
        let _ = std::os::unix::fs::symlink(&file, &link);
        let (mounted, exe) = (Path::new("/tmp/.mount_x"), Path::new("/tmp/.mount_x/usr/bin/projectcraft"));
        assert_eq!(appimage(&link, mounted, exe).as_ref(), Some(&file));
        for (image, mounted, exe) in [
            (dir.join("gone.AppImage").as_path(), mounted, exe),
            (Path::new("P.AppImage"), mounted, exe),
            (&dir, mounted, exe),
            (&file, mounted, Path::new("/usr/bin/projectcraft")),
            (&file, Path::new(""), exe),
        ] {
            assert_eq!(appimage(image, mounted, exe), None, "{image:?} {exe:?}");
        }
        assert!(is_writable(&dir) && !is_writable(&dir.join("gone")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_registry_of_this_computer_is_read() {
        let windows = registry(r"HKLM\Software\Microsoft\Windows NT\CurrentVersion", Some("SystemRoot"), "REG_SZ").unwrap();
        assert!(Path::new(&windows).is_dir(), "{windows}");
        assert_eq!(registry(r"HKLM\Software\Policies\ProjectCraft-none", None, "REG_SZ"), None);
    }

    #[test]
    fn a_registry_value_is_read_in_any_language() {
        let said = "\r\nHKEY_LOCAL_MACHINE\\Software\\X\r\n    (Standard)    REG_SZ    C:\\Program Files\\ProjectCraft\\projectcraft.exe\r\n\r\n";
        assert_eq!(value_in(said, "REG_SZ").as_deref(), Some("C:\\Program Files\\ProjectCraft\\projectcraft.exe"));
        assert_eq!(value_in("    DisableAutomaticUpdates    REG_DWORD    0x1\r\n", "REG_DWORD").as_deref(), Some("0x1"));
        for none in ["", "    (Default)    REG_SZ    \r\n", "    X    REG_DWORD    0x1"] {
            assert_eq!(value_in(none, "REG_SZ"), None);
        }
    }
}
