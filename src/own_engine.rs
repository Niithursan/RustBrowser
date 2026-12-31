//! What own-engine tabs share in one browser process: the test pages and fonts
//! that ship inside the browser, the launcher that starts page processes, and the
//! network process that fetches real sites ([`crate::own_fetch`]).
//!
//! The test pages are `engine/pages/` and the fonts `engine/fonts/`, built into
//! the browser so they cannot be changed beside it. The page program
//! (`rust-browser-page.exe`) ships beside the browser; the launcher copies it
//! into a folder of its own and lets each page process run it only while it
//! starts. The network program (`rust-browser-network.exe`) is handled the same way.
use crate::{
    native_proxy,
    own_fetch::Fetching,
    own_tab::{OwnTab, Starter},
    page_area::Listener,
};
use page_bridge::{
    host::SharedFonts,
    message::{FONT_FILES, FileKind},
    windows::{Launcher, Lockdown, Program},
};
use rust_browser::{
    own_place::{Place, Sites},
    test_pages,
};
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

/// A test page's file, by its name in `test_pages::NAMES`.
fn page_html(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "start" => include_bytes!("../engine/pages/start.html"),
        "article" => include_bytes!("../engine/pages/article.html"),
        "boxes" => include_bytes!("../engine/pages/boxes.html"),
        "broken" => include_bytes!("../engine/pages/broken.html"),
        "columns" => include_bytes!("../engine/pages/columns.html"),
        "discussion" => include_bytes!("../engine/pages/discussion.html"),
        "flexbox" => include_bytes!("../engine/pages/flexbox.html"),
        "forms" => include_bytes!("../engine/pages/forms.html"),
        "lists" => include_bytes!("../engine/pages/lists.html"),
        "long" => include_bytes!("../engine/pages/long.html"),
        "magazine" => include_bytes!("../engine/pages/magazine.html"),
        "pictures" => include_bytes!("../engine/pages/pictures.html"),
        "rules" => include_bytes!("../engine/pages/rules.html"),
        "grid" => include_bytes!("../engine/pages/grid.html"),
        "scrolling" => include_bytes!("../engine/pages/scrolling.html"),
        "sections" => include_bytes!("../engine/pages/sections.html"),
        "tables" => include_bytes!("../engine/pages/tables.html"),
        _ => return None,
    })
}

/// Every style sheet beside the test pages, by file name.
const STYLE_SHEETS: [(&str, &[u8]); 5] = [
    (
        "rules-alternate.css",
        include_bytes!("../engine/pages/rules-alternate.css"),
    ),
    (
        "rules-imported.css",
        include_bytes!("../engine/pages/rules-imported.css"),
    ),
    (
        "rules-never.css",
        include_bytes!("../engine/pages/rules-never.css"),
    ),
    (
        "rules-print.css",
        include_bytes!("../engine/pages/rules-print.css"),
    ),
    ("rules.css", include_bytes!("../engine/pages/rules.css")),
];

/// Every picture beside the test pages, by file name. A page gets them as the files they
/// are: only its page process decodes them.
const IMAGES: [(&str, &[u8]); 15] = [
    (
        "pictures-balloon.gif",
        include_bytes!("../engine/pages/pictures-balloon.gif"),
    ),
    (
        "pictures-balloon.png",
        include_bytes!("../engine/pages/pictures-balloon.png"),
    ),
    (
        "pictures-damaged.png",
        include_bytes!("../engine/pages/pictures-damaged.png"),
    ),
    (
        "pictures-deep.png",
        include_bytes!("../engine/pages/pictures-deep.png"),
    ),
    (
        "pictures-grey.jpg",
        include_bytes!("../engine/pages/pictures-grey.jpg"),
    ),
    (
        "pictures-grey.png",
        include_bytes!("../engine/pages/pictures-grey.png"),
    ),
    (
        "pictures-house.png",
        include_bytes!("../engine/pages/pictures-house.png"),
    ),
    (
        "pictures-interlaced.gif",
        include_bytes!("../engine/pages/pictures-interlaced.gif"),
    ),
    (
        "pictures-leaves.png",
        include_bytes!("../engine/pages/pictures-leaves.png"),
    ),
    (
        "pictures-progressive.jpg",
        include_bytes!("../engine/pages/pictures-progressive.jpg"),
    ),
    (
        "pictures-ring.png",
        include_bytes!("../engine/pages/pictures-ring.png"),
    ),
    (
        "pictures-scene.jpg",
        include_bytes!("../engine/pages/pictures-scene.jpg"),
    ),
    (
        "pictures-scene.png",
        include_bytes!("../engine/pages/pictures-scene.png"),
    ),
    (
        "pictures-strip.png",
        include_bytes!("../engine/pages/pictures-strip.png"),
    ),
    (
        "pictures-turned.jpg",
        include_bytes!("../engine/pages/pictures-turned.jpg"),
    ),
];

/// The fonts of `FONT_FILES`, in its order.
const FONTS: [&[u8]; FONT_FILES.len()] = [
    include_bytes!("../engine/fonts/LiberationSerif-Regular.ttf"),
    include_bytes!("../engine/fonts/LiberationSerif-Italic.ttf"),
    include_bytes!("../engine/fonts/LiberationSerif-Bold.ttf"),
    include_bytes!("../engine/fonts/LiberationSerif-BoldItalic.ttf"),
    include_bytes!("../engine/fonts/LiberationSans-Regular.ttf"),
    include_bytes!("../engine/fonts/LiberationSans-Italic.ttf"),
    include_bytes!("../engine/fonts/LiberationSans-Bold.ttf"),
    include_bytes!("../engine/fonts/LiberationSans-BoldItalic.ttf"),
    include_bytes!("../engine/fonts/LiberationMono-Regular.ttf"),
    include_bytes!("../engine/fonts/LiberationMono-Italic.ttf"),
    include_bytes!("../engine/fonts/LiberationMono-Bold.ttf"),
    include_bytes!("../engine/fonts/LiberationMono-BoldItalic.ttf"),
];

/// The contents of the test page `name`.
pub fn page(name: &str) -> Option<&'static [u8]> {
    page_html(test_pages::name(&test_pages::address(name))?)
}

/// The style sheet or picture that a test page asks for by this address. There is
/// nothing else: test pages load nothing from the network.
pub fn file(kind: FileKind, address: &str) -> Option<&'static [u8]> {
    let files: &[(&str, &[u8])] = match kind {
        FileKind::StyleSheet => &STYLE_SHEETS,
        FileKind::Picture => &IMAGES,
    };
    let mut files = files.iter();
    let (_, bytes) = files.find(|(name, _)| test_pages::address(name) == address)?;
    Some(bytes)
}

/// The program beside the browser. A test binary sits one folder below
/// it (`target/debug/deps`), so tests also look one folder up.
fn beside_browser(program: Program) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = exe.parent().ok_or("The browser's folder is unknown.")?;
    let name = program.file_name();
    let beside = folder.join(name);
    #[cfg(test)]
    if !beside.exists()
        && let Some(above) = folder.parent().map(|f| f.join(name))
        && above.exists()
    {
        return Ok(above);
    }
    if beside.exists() {
        Ok(beside)
    } else {
        Err(format!(
            "The own engine's program {name} is missing beside Rust Browser."
        ))
    }
}

/// How tightly page processes are locked down: always LPAC in the browser.
/// Native tests on CI machines, where LPAC is not checked, ask for a standard
/// AppContainer with `PAGE_LOCKDOWN=appcontainer`; nothing else can.
fn lockdown() -> Lockdown {
    #[cfg(test)]
    if std::env::var("PAGE_LOCKDOWN").as_deref() == Ok("appcontainer") {
        return Lockdown::AppContainer;
    }
    Lockdown::Lpac
}

/// The build number of the Windows this runs on; `None` if it does not say. Unlike
/// other ways to ask, this one does not go by what the program's manifest names.
fn windows_build() -> Option<u32> {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::System::SystemInformation::OSVERSIONINFOW,
    };
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `version` is a valid structure of the size it states, and lives until
    // the call returns.
    let told = unsafe { RtlGetVersion(&mut version) };
    told.is_ok().then_some(version.dwBuildNumber)
}

/// Started the first time an own-engine tab opens, and kept for the browser's run.
pub struct OwnEngine {
    starter: Rc<Starter>,
}

/// Where every own engine of a test process is led from its start, for tabs that are
/// restored before a test can call [`OwnEngine::use_test_server`].
#[cfg(test)]
pub static TEST_SERVER: std::sync::OnceLock<page_bridge::windows::TestServer> =
    std::sync::OnceLock::new();

impl OwnEngine {
    /// `wake` is called, also from other threads, whenever [`OwnEngine::fetching`] has
    /// something to do.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Result<OwnEngine, String> {
        let page = beside_browser(Program::Page)?;
        // Without it real sites fail to load, and test pages open as ever.
        let network = beside_browser(Program::Network).ok();
        let mut programs = vec![(Program::Page, page.as_path())];
        programs.extend(network.as_deref().map(|path| (Program::Network, path)));
        let launcher = Launcher::new(lockdown(), &programs).map_err(|e| e.to_string())?;
        let fonts = SharedFonts::new(FONTS)
            .map_err(|e| format!("The own engine's fonts could not be shared ({e})."))?;
        let sites = Sites::of_this_build(windows_build());
        // No test may open a real site: only a server of its own opens the gate for it.
        #[cfg(test)]
        let sites = Sites {
            gate_passed: false,
            ..sites
        };
        let own_engine = OwnEngine {
            starter: Rc::new(Starter {
                launcher,
                fonts,
                fetching: Fetching::new(wake),
                sites: Cell::new(sites),
                proxy: Cell::new(native_proxy::read),
                expiry_dismissed: Cell::new(false),
            }),
        };
        #[cfg(test)]
        if let Some(server) = TEST_SERVER.get() {
            let mut own_engine = own_engine;
            own_engine.use_test_server(server.clone());
            return Ok(own_engine);
        }
        Ok(own_engine)
    }

    /// The one network process, if a tab shows a real site.
    pub fn fetching(&self) -> &Fetching {
        &self.starter.fetching
    }

    /// Opens addresses although the gate is shut in tests, but only from this server of a test:
    /// the network program needs its feature `test-server` for that, and reaches nothing
    /// else then.
    #[cfg(test)]
    pub fn use_test_server(&mut self, server: page_bridge::windows::TestServer) {
        let starter = Rc::get_mut(&mut self.starter).expect("a tab is open");
        starter.launcher.use_test_server(server);
        self.change_sites(|sites| sites.gate_passed = true);
        // It is reached without this computer's network.
        self.use_proxy(|| rust_browser::own_place::Proxy::None);
    }

    /// Takes this for the proxy that Windows is set to use from now on.
    #[cfg(test)]
    pub fn use_proxy(&self, proxy: fn() -> rust_browser::own_place::Proxy) {
        self.starter.proxy.set(proxy);
    }

    /// Has the browser take this Windows for one that leaves shared memory out of what it
    /// tells of a program's memory.
    #[cfg(test)]
    pub fn simulate_older_windows(&self) {
        self.starter.launcher.simulate_older_windows();
    }

    /// Changes what decides whether addresses open from now on.
    #[cfg(test)]
    pub fn change_sites(&self, change: impl FnOnce(&mut Sites)) {
        let mut sites = self.starter.sites.get();
        change(&mut sites);
        self.starter.sites.set(sites);
    }

    /// Asks every page process started from now on to misbehave as `how`. Only a page
    /// program built with its feature `misbehave` can.
    #[cfg(test)]
    pub fn misbehave(&mut self, how: &'static str) {
        let starter = Rc::get_mut(&mut self.starter).expect("a tab is open");
        starter.launcher.misbehave(how);
    }

    /// The same for one program only.
    #[cfg(test)]
    pub fn misbehave_only(&mut self, program: Program, how: &'static str) {
        let starter = Rc::get_mut(&mut self.starter).expect("a tab is open");
        starter.launcher.misbehave_only(program, how);
    }

    /// The staged copy of the page program, which a native test removes so
    /// that no page process can start.
    #[cfg(test)]
    pub fn staged_program(&self) -> PathBuf {
        self.starter.launcher.staged_program(Program::Page)
    }

    /// Makes a hole in the lockdown of the page processes started from now on.
    #[cfg(test)]
    pub fn make_hole(&self, hole: Option<page_bridge::windows::Hole>) {
        self.starter.launcher.make_hole(hole);
    }

    /// Ends the next `times` page processes as if Windows reported low memory.
    #[cfg(test)]
    pub fn simulate_low_memory(&self, times: u32) {
        self.starter.launcher.simulate_low_memory(times);
    }

    /// Opens `place`: a page in a new page process, drawn into a page area in
    /// `parent`, or the refusal page. `listener` hears of shortcuts, focus and when to pump the tab.
    pub fn open(
        &self,
        place: Place,
        parent: &winit::window::Window,
        listener: Listener,
    ) -> Result<OwnTab, String> {
        use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let parent = match parent.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => {
                windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _)
            }
            _ => return Err("The browser window has no Windows handle.".into()),
        };
        OwnTab::start(Rc::clone(&self.starter), place, Some(parent), listener)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every machine that runs these tests has a Windows that is accepted.
    #[test]
    fn windows_tells_its_build_number() {
        let build = windows_build().unwrap();
        assert!((22_000..100_000).contains(&build), "{build}");
    }

    #[test]
    fn every_test_page_ships_with_its_style_sheets_and_pictures() {
        for name in test_pages::NAMES {
            // Only Discussion is in quirks mode, like the old pages it stands for.
            let standard = page(name).unwrap().starts_with(b"<!DOCTYPE html>");
            assert_eq!(standard, name != "discussion", "{name}");
        }
        assert!(page("first").is_none());
        assert!(page("../start").is_none());
        for (kind, files) in [
            (FileKind::StyleSheet, &STYLE_SHEETS[..]),
            (FileKind::Picture, &IMAGES[..]),
        ] {
            for (name, bytes) in files {
                assert_eq!(file(kind, &test_pages::address(name)), Some(*bytes));
            }
        }
        let sheet = test_pages::address("rules.css");
        assert!(file(FileKind::StyleSheet, &sheet).is_some());
        assert!(file(FileKind::Picture, &sheet).is_none());
        assert!(file(FileKind::StyleSheet, "rules.css").is_none());
        assert!(file(FileKind::StyleSheet, "https://a.example/rules.css").is_none());
        // Every file beside the pages is built in.
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("engine/pages");
        let mut files: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        let mut built_in: Vec<String> = test_pages::NAMES
            .iter()
            .map(|name| format!("{name}.html"))
            .chain(
                STYLE_SHEETS
                    .iter()
                    .chain(&IMAGES)
                    .map(|(file, _)| (*file).to_owned()),
            )
            .collect();
        built_in.sort();
        assert_eq!(files, built_in);
    }

    #[test]
    fn the_built_in_fonts_are_the_engine_s() {
        let read = |name: &str| {
            std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("engine/fonts")
                    .join(name),
            )
            .unwrap()
        };
        for (bytes, name) in FONTS.iter().zip(FONT_FILES) {
            assert!(*bytes == read(name), "{name}");
        }
    }
}
