//! The page program. The browser starts it locked down, one per tab; it is not
//! meant to be run by hand. It opens no files and no network: everything
//! comes from the browser. It must not link user32 or gdi32, which do not load
//! with Win32k system calls disabled.
#![windows_subsystem = "windows"]

/// A page process that cannot get memory ends at once with its own exit code,
/// so the browser shows "over 1 GiB" rather than "crashed".
#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: page_bridge::windows::PageAllocator = page_bridge::windows::PageAllocator;

fn main() {
    std::process::exit(run());
}

#[cfg(windows)]
fn run() -> i32 {
    use page_bridge::message::FONT_FILES;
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
        fn fonts(
            &mut self,
            handle: u64,
            lengths: [u32; FONT_FILES.len()],
        ) -> Option<own_engine::Fonts> {
            let lengths = lengths.map(|n| n as usize);
            let total = lengths.iter().sum::<usize>();
            let memory = GivenMemory::map(handle, total.max(1), false)?;
            let mut files = [const { Vec::new() }; FONT_FILES.len()];
            let mut at = 0;
            for (file, length) in files.iter_mut().zip(lengths) {
                *file = memory.read(at, length)?;
                at += length;
            }
            Some(own_engine::Fonts::new(files))
        }
        #[cfg(feature = "misbehave")]
        fn attack(&mut self, order: &str) -> String {
            match page_bridge::windows::attack::attack(order) {
                Some(error) => format!("{order}: {error}"),
                None => format!("{order}: not an order"),
            }
        }
    }

    // Keeps the text in the program.
    #[cfg(feature = "misbehave")]
    std::hint::black_box(page_program::TEST_ONLY_MODES);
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
        misbehave_after(&exit);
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

/// Does what the loop handed back to the misbehaving mode. Test builds only.
#[cfg(all(windows, feature = "misbehave"))]
fn misbehave_after(exit: &page_program::Exit) {
    use page_program::{Exit, Misbehaviour};
    let rest = || loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    };
    match exit {
        Exit::Crash => std::process::abort(),
        Exit::Then(Misbehaviour::Hang) => rest(),
        Exit::Then(Misbehaviour::GrowMemory) => {
            // Each piece is filled in, so it is really used; the job refuses
            // one past the limit and the allocator ends the process.
            let mut kept: Vec<Vec<u8>> = Vec::new();
            loop {
                kept.push(std::hint::black_box(vec![1; 64 << 20]));
            }
        }
        Exit::Then(Misbehaviour::GrowSharedMemory) => {
            page_bridge::windows::grow_shared_memory(
                page_bridge::windows::MEMORY_LIMIT as usize + (256 << 20),
            );
            rest()
        }
        _ => {}
    }
}

#[cfg(not(windows))]
fn run() -> i32 {
    // Page processes exist only on Windows so far; the loop is tested everywhere.
    2
}
