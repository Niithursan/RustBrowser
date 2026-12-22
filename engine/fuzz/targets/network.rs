#![no_main]

#[path = "../../../page-bridge/tests/crashes/reader.rs"]
mod reader;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| reader::network(bytes));
