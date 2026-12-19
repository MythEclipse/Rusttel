#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = app::logs::query::parse(text);
        let _ = app::logs::metric::parse_metric(text);
    }
});
