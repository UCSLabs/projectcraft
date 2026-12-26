//! Files of other programs: Microsoft Project's `.mpp` and XML, Excel workbooks, CSV and text.
#![no_main]

use libfuzzer_sys::fuzz_target;
use projectcraft_engine::Session;
use projectcraft_engine::interchange::{Format, detect};

fuzz_target!(|bytes: &[u8]| {
    let formats = match detect(bytes) {
        Some(format) => vec![format],
        // Text has nothing to tell it by.
        None => vec![Format::Csv, Format::Txt],
    };
    for format in formats {
        // As the app imports: read, checked and scheduled. It saves then, and opens again.
        if let Ok(session) = Session::import(format, bytes) {
            let _ = session.usage();
            let saved = session.save_json().expect("an imported plan saves");
            Session::load_json(&saved).expect("a saved plan opens");
        }
    }
});
