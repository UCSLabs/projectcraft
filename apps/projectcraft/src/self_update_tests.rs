//! With files of this test's own, and windows that are real processes.

use super::*;

const IMAGE: &str = "linux-x86_64.AppImage";

fn scratch(name: &str) -> Folders {
    let dir = std::env::temp_dir().join(format!("projectcraft-self-update-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Folders(dir.canonicalize().unwrap())
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// In place of the signature: any file with a name that fits.
fn unsigned(dir: &Path, ending: &str) -> Option<Signed> {
    fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let (version, path) = (Version::of_file(e.file_name().to_str()?, ending)?, e.path());
        Some(Signed { version, sha256: sha256(&mut File::open(&path).ok()?)?, file: File::open(&path).ok()?, path })
    })
}

fn open(f: &Folders) -> Window {
    Window::open(f, Duration::from_secs(2)).unwrap()
}

/// Once the last one is known to have gone: a process that another test is starting holds a copy of its lock for
/// a moment.
fn open_alone(f: &Folders) -> Window {
    let began = Instant::now();
    loop {
        let window = open(f);
        if window.alone {
            return window;
        }
        assert!(began.elapsed() < Duration::from_secs(5), "another window is open");
        drop(window);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A program that is an AppImage here, whose next version is ready.
fn image(f: &Folders) -> (Way, PathBuf) {
    let program = f.0.join("ProjectCraft.AppImage");
    fs::write(&program, "the old one").unwrap();
    fs::create_dir_all(f.updates()).unwrap();
    fs::write(f.updates().join(v("99.0.0").file_name(way_ending())), "the new one").unwrap();
    (Way::AppImage(program.clone()), program)
}

fn way_ending() -> &'static str {
    Way::AppImage(PathBuf::new()).ending().unwrap_or(IMAGE)
}

fn close(f: &Folders, way: &Way, window: Window, leave: Option<Leave>) -> (Result<(), String>, Option<Version>) {
    let mut skipped = None;
    let done = on_close_with(f, way, window, leave, None, |s| skipped = Some(s.clone()), &unsigned);
    (done, skipped)
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

/// Not a test of its own: a window in another process, until its input ends.
#[test]
#[ignore = "started by the other tests"]
fn another_window() {
    let Some(dir) = std::env::var_os("PROJECTCRAFT_TEST_WINDOW") else { return };
    let _window = Window::open(&Folders(dir.into()), Duration::from_secs(5)).unwrap();
    println!("open");
    let _ = io::Read::read(&mut io::stdin(), &mut [0]);
}

fn in_another_process(f: &Folders) -> std::process::Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "self_update::tests::another_window", "--ignored", "--nocapture"])
        .env("PROJECTCRAFT_TEST_WINDOW", &f.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = io::BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("open") {
        line.clear();
        assert!(io::BufRead::read_line(&mut said, &mut line).unwrap() > 0, "it never opened");
    }
    child
}

#[test]
fn only_the_last_window_to_close_installs() {
    let f = scratch("last");
    let (way, program) = image(&f);
    let first = open(&f);
    assert!(first.alone && first.is_last());
    let mut other = in_another_process(&f);
    assert!(!first.is_last() && !open(&f).alone);
    assert_eq!(close(&f, &way, first, None).0, Ok(()));
    assert_eq!(text(&program), "the old one", "the other window is still open");
    // One that is killed holds nothing up.
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(close(&f, &way, open(&f), None).0, Ok(()));
    assert_eq!(text(&program), "the new one");
    fs::remove_dir_all(&f.0).unwrap();
}

#[test]
fn a_start_while_it_is_installed_waits_or_is_refused() {
    let f = scratch("busy");
    let alone = open(&f).close().unwrap();
    assert!(Window::open(&f, Duration::from_millis(120)).is_none());
    std::thread::scope(|s| {
        let waits = s.spawn(|| Window::open(&f, Duration::from_secs(10)).is_some());
        std::thread::sleep(Duration::from_millis(100));
        drop(alone);
        assert!(waits.join().unwrap());
    });
    fs::remove_dir_all(&f.0).unwrap();
}

#[test]
fn a_new_version_is_put_in_place_and_the_old_one_can_be_gone_back_to() {
    let (f, running) = (scratch("image"), running().unwrap());
    let (way, program) = image(&f);
    assert_eq!(f.kept(&way), None);
    assert_eq!(close(&f, &way, open(&f), None), (Ok(()), None));
    assert_eq!(text(&program), "the new one");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&program).unwrap().permissions()) & 0o777, 0o755);
    assert!(!f.updates().exists() && f.kept(&way) == Some(running.clone()));
    // The new version: it runs, and there is nothing to say.
    assert_eq!(at_start(&f, &v("99.0.0"), &open(&f), &way), Started::default());
    settle(&f, &v("99.0.0"));
    assert!(!f.record().exists());
    // And back (this program is still the older one, so its own version is what is skipped here).
    let (done, skipped) = close_back(&f, &way);
    assert_eq!((done, skipped), (Ok(()), Some(running)));
    assert_eq!(text(&program), "the old one");
    assert!(f.kept(&way).is_none() && Record::read(&f).unwrap().back);
    let left: Vec<_> = fs::read_dir(&f.0).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with('.')).collect();
    assert!(left.is_empty(), "{left:?}");
    fs::remove_dir_all(&f.0).unwrap();
}

/// Going back starts the program again; here that is no program, which is all that may fail.
fn close_back(f: &Folders, way: &Way) -> (Result<(), String>, Option<Version>) {
    let (done, skipped) = close(f, way, open(f), Some(Leave::GoBack));
    // (macOS hands a file that is no program to the shell.)
    if let Err(e) = done {
        assert!(e.contains("couldn't be started again"), "{e}");
    }
    (Ok(()), skipped)
}

#[test]
fn a_failure_at_any_step_leaves_a_program_that_starts() {
    let f = scratch("fails");
    let (way, program) = image(&f);
    // The file changed between its check and its copy.
    let changed = |dir: &Path, ending: &str| unsigned(dir, ending).map(|s| Signed { sha256: [0; 32], ..s });
    let done = on_close_with(&f, &way, open(&f), None, None, |_| {}, &changed);
    assert!(done.unwrap_err().contains("isn't the file that was checked"));
    // The old one can't be kept.
    fs::write(f.previous(), "a file where a folder goes").unwrap();
    assert!(close(&f, &way, open(&f), None).0.is_err());
    assert_eq!(text(&program), "the old one");
    // The next start says so, once.
    let (running, window) = (running().unwrap(), open(&f));
    assert_eq!(at_start(&f, &running, &window, &way).not_installed, Some(v("99.0.0")));
    assert_eq!(at_start(&f, &running, &window, &way), Started::default());
    drop(window);
    // Not where the last install can't be recorded, nor an older version, nor one the project didn't sign.
    fs::remove_file(f.previous()).unwrap();
    fs::create_dir(f.record()).unwrap();
    assert!(close(&f, &way, open(&f), None).0.is_err());
    fs::remove_dir(f.record()).unwrap();
    let real = on_close(&f, &way, open(&f), None, None, |_| {});
    assert_eq!((real, text(&program).as_str()), (Ok(()), "the old one"));
    fs::rename(f.updates().join(v("99.0.0").file_name(way_ending())), f.updates().join(v("0.0.1").file_name(way_ending()))).unwrap();
    assert_eq!(close(&f, &way, open(&f), None).0, Ok(()));
    assert_eq!(text(&program), "the old one");
    fs::remove_dir_all(&f.0).unwrap();
}

#[test]
fn a_version_that_fails_to_start_twice_offers_to_go_back() {
    let (f, now) = (scratch("starts"), v("99.0.0"));
    let way = Way::AppImage(f.0.join("x.AppImage"));
    let Some(ending) = way.ending() else { return };
    let record = Record { from: v("0.3.0"), to: now.clone(), back: false, starts: 0 };
    record.write(&f).unwrap();
    fs::create_dir_all(f.previous()).unwrap();
    fs::write(f.previous().join(v("0.3.0").file_name(ending)), "").unwrap();
    let start = || at_start(&f, &now, &open_alone(&f), &way).go_back;
    assert_eq!((start(), start()), (None, None));
    // Beside a window that is open, it works.
    let window = open(&f);
    assert_eq!(at_start(&f, &now, &open(&f), &way), Started::default());
    drop(window);
    assert_eq!(start(), Some(v("0.3.0")));
    settle(&f, &now);
    assert_eq!(start(), None);
    // Not where that version isn't kept, nor from one gone back to.
    Record { starts: 5, from: v("0.2.0"), ..record.clone() }.write(&f).unwrap();
    assert_eq!(start(), None);
    Record { starts: 5, back: true, ..record }.write(&f).unwrap();
    assert_eq!(start(), None);
    for bad in ["", "x", "1.0.0", "1.0.0 2.0.0 on", "1.0.0 2.0.0 on -1", "\u{fffd}"] {
        fs::write(f.record(), bad).unwrap();
        assert_eq!(Record::read(&f), None, "{bad}");
    }
    fs::remove_dir_all(&f.0).unwrap();
}

#[test]
fn an_msi_is_installed_by_a_copy_of_the_program_once_this_one_has_gone() {
    let f = scratch("msi");
    let way = Way::Msi;
    let Some(ending) = way.ending() else { return };
    let put = |dir: PathBuf, version: &str| {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(v(version).file_name(ending)), version).unwrap();
    };
    let on = Job { back: false, program: Some("/a b/projectcraft.exe".into()), reopen: Some("/plans/x y.projectcraft".into()) };
    assert_eq!(Job::parse(&on.clone().args()), Some(on.clone()));
    assert_eq!(Job::parse(&["--sample".into(), "on".into()]), None);
    // A no to the administrator's prompt: all stays.
    put(f.updates(), "98.0.0");
    assert!(!finish_with(&on, &f, &way, &unsigned, &mut |_| false) && f.updates().exists());
    let mut ran = Vec::new();
    let mut install = |msi: &Path| {
        ran.push(text(msi));
        // Nothing of ProjectCraft can start meanwhile.
        Window::open(&f, Duration::ZERO).is_none()
    };
    assert!(finish_with(&on, &f, &way, &unsigned, &mut install));
    assert_eq!(f.kept(&way), None, "the first was installed by hand");
    put(f.updates(), "99.0.0");
    assert!(finish_with(&on, &f, &way, &unsigned, &mut install));
    assert_eq!(f.kept(&way), Some(v("98.0.0")));
    // Going back never installs a newer one.
    let back = Job { back: true, ..on };
    assert!(!finish_with(&back, &f, &way, &unsigned, &mut |_| true));
    fs::remove_dir_all(f.previous()).unwrap();
    put(f.previous(), "0.0.1");
    assert!(finish_with(&back, &f, &way, &unsigned, &mut install) && f.kept(&way).is_none());
    assert!(f.current().join(v("0.0.1").file_name(ending)).exists());
    assert_eq!(ran, ["98.0.0", "99.0.0", "0.0.1"]);
    fs::remove_dir_all(&f.0).unwrap();
}
