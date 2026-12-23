#![no_main]

mod decoder;

libfuzzer_sys::fuzz_target!(
    init: decoder::pass_over_its_panics(),
    |bytes: &[u8]| readers::jpeg(bytes)
);
