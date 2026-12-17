#![no_main]

/// libFuzzer stops at every panic, caught or not. Those the engine is meant to
/// survive are no find.
fn pass_over_the_decoders_panics() {
    let stop = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if !readers::in_png_decoder(panic) {
            stop(panic);
        }
    }));
}

libfuzzer_sys::fuzz_target!(
    init: pass_over_the_decoders_panics(),
    |bytes: &[u8]| readers::png(bytes)
);
