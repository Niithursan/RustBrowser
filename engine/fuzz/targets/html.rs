#![no_main]

#[path = "../../tests/crashes/readers.rs"]
#[allow(dead_code)]
mod readers;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| readers::html(bytes));
