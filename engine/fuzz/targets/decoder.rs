//! What the targets for picture files share.

/// libFuzzer stops at every panic, caught or not. Those the engine is meant to
/// survive are no find.
pub fn pass_over_its_panics() {
    let stop = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if !readers::in_picture_decoder(panic) {
            stop(panic);
        }
    }));
}
