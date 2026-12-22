#![no_main]

#[path = "../../../request-rules/tests/crashes/reader.rs"]
mod reader;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| reader::picture(bytes));
