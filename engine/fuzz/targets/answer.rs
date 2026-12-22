#![no_main]

#[path = "../../../fetching/tests/crashes/reader.rs"]
mod reader;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| reader::answer(bytes));
