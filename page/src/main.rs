//! The page program. The browser starts it locked down, one per tab; it is not
//! meant to be run by hand. It opens no files and no network: everything
//! comes from the browser. It must not link user32 or gdi32, which do not load
//! with Win32k system calls disabled.
#![windows_subsystem = "windows"]

fn main() {
    std::process::exit(run());
}

#[cfg(windows)]
fn run() -> i32 {
    use page_bridge::windows::{GivenMemory, PageEnds};
    use page_program::{Memory, PictureMemory, serve};

    struct Shared;
    struct Writable(GivenMemory);

    impl PictureMemory for Writable {
        fn write(&mut self, bytes: &[u8]) {
            self.0.write(bytes);
        }
    }

    impl Memory for Shared {
        type Picture = Writable;
        fn picture(&mut self, handle: u64, length: usize) -> Option<Writable> {
            GivenMemory::map(handle, length, true).map(Writable)
        }
        fn fonts(&mut self, handle: u64, lengths: [u32; 3]) -> Option<own_engine::Fonts> {
            let [serif, sans, mono] = lengths.map(|n| n as usize);
            let memory = GivenMemory::map(handle, (serif + sans + mono).max(1), false)?;
            Some(own_engine::Fonts {
                serif: memory.read(0, serif)?,
                sans: memory.read(serif, sans)?,
                mono: memory.read(serif + sans, mono)?,
            })
        }
    }

    let args: Vec<String> = std::env::args().collect();
    let Some(mut ends) = PageEnds::from_args(&args) else {
        return 2;
    };
    // The lockdown's effect: this open must be refused. The browser checks the
    // answer before it sends anything.
    let refused = match std::fs::File::open(&ends.sentinel) {
        Ok(_) => 0,
        Err(error) => error.raw_os_error().map_or(u32::MAX, |code| code as u32),
    };
    #[cfg(feature = "misbehave")]
    if let Some(name) = ends.misbehaviour.take() {
        let Some(how) = page_program::Misbehaviour::from_name(&name) else {
            return 2;
        };
        let exit = page_program::serve_misbehaving(
            ends.process,
            refused,
            &mut ends.from_browser,
            &mut ends.to_browser,
            &mut Shared,
            how,
        );
        if exit == page_program::Exit::Crash {
            std::process::abort();
        }
        return exit.code();
    }
    serve(
        ends.process,
        refused,
        &mut ends.from_browser,
        &mut ends.to_browser,
        &mut Shared,
    )
    .code()
}

#[cfg(not(windows))]
fn run() -> i32 {
    // Page processes exist only on Windows so far; the loop is tested everywhere.
    2
}
