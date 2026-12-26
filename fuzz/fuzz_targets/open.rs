//! ProjectCraft's own files.
#![no_main]

use libfuzzer_sys::fuzz_target;
use projectcraft_engine::Session;

fuzz_target!(|text: &str| {
    if let Ok(session) = Session::load_json(text) {
        let _ = session.usage();
        let saved = session.save_json().expect("an opened plan saves");
        Session::load_json(&saved).expect("a saved plan opens");
    }
});
