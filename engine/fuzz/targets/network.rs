#![no_main]

#[path = "../../../page-bridge/tests/crashes/messages.rs"]
mod messages;
#[path = "../../../page-bridge/tests/crashes/network_reader.rs"]
mod reader;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| reader::network(bytes));
