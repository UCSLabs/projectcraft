//! Files of other programs: Microsoft Project's `.mpp` and XML, Excel workbooks, CSV and text.
#![no_main]

use libfuzzer_sys::fuzz_target;
use projectcraft_engine::Session;
use projectcraft_engine::interchange::{Format, detect, import};

fuzz_target!(|bytes: &[u8]| {
    let formats = match detect(bytes) {
        Some(format) => vec![format],
        // Text has nothing to tell it by.
        None => vec![Format::Csv, Format::Txt],
    };
    for format in formats {
        if let Ok(read) = import(format, bytes) {
            // What was read is scheduled, and saves and opens again.
            let session = Session::new(read.project);
            let _ = session.usage();
            let saved = session.save_json().expect("an imported plan saves");
            Session::load_json(&saved).expect("a saved plan opens");
        }
    }
});
