//! The engine a tab's page is drawn by. A tab keeps its engine for its whole life.
//!
//! Everything both engines share goes through [`ContentEngine`]; anything only
//! WebView2 has (extensions, find, zoom, print, sleeping, script calls) goes
//! through [`TabEngine::system`], so every such use already decides what a tab
//! without it does.
use crate::{engine::Engine, own_tab::OwnTab};
use rust_browser::engine_api::{
    ContentEngine, EngineResult, HostIntegration, LoadTarget, NavigationCommand, PageArea,
};
use windows::Win32::Foundation::HWND;

#[expect(
    clippy::large_enum_variant,
    reason = "a window holds at most 64 tabs; boxing would change every system-engine tab"
)]
pub enum TabEngine {
    /// WebView2.
    System(Engine),
    /// The own engine, showing a test page (`rust-browser:test/<name>`).
    Own(OwnTab),
}

impl TabEngine {
    /// The system engine, for features only it has; `None` for a tab drawn by
    /// another engine.
    pub fn system(&self) -> Option<&Engine> {
        match self {
            Self::System(engine) => Some(engine),
            Self::Own(_) => None,
        }
    }

    /// The own engine, for an own-engine tab.
    pub fn own(&self) -> Option<&OwnTab> {
        match self {
            Self::System(_) => None,
            Self::Own(tab) => Some(tab),
        }
    }

    /// The window the page is shown in, a child of the browser window: the
    /// WebView2 controller's host window, or the own engine's page area.
    pub fn window(&self) -> windows::core::Result<HWND> {
        match self {
            Self::System(engine) => crate::engine::host_window(&engine.view),
            Self::Own(tab) => Ok(tab.area().hwnd()),
        }
    }

    /// The system engine of a tab a native test fixture opened itself, which is
    /// always one; the fixture fails if it is not.
    #[cfg(test)]
    pub fn web(&self) -> &Engine {
        match self {
            Self::System(engine) => engine,
            Self::Own(_) => panic!("an own-engine tab has no system engine"),
        }
    }

    fn shared(&self) -> &dyn ContentEngine {
        match self {
            Self::System(engine) => engine,
            Self::Own(tab) => tab,
        }
    }
}

/// Stacks `view`'s window directly below `above`'s, so `above` keeps covering
/// it while it draws its first frame.
pub fn place_behind(view: &TabEngine, above: &TabEngine) -> windows::core::Result<()> {
    match (view, above) {
        (TabEngine::System(view), TabEngine::System(above)) => {
            crate::engine::place_behind(&view.view, &above.view)
        }
        (view, above) => crate::engine::place_window_behind(view.window()?, above.window()?),
    }
}

impl ContentEngine for TabEngine {
    fn integration(&self) -> HostIntegration {
        self.shared().integration()
    }
    fn load(&self, target: &LoadTarget) -> EngineResult<()> {
        self.shared().load(target)
    }
    fn navigate(&self, command: NavigationCommand) -> EngineResult<()> {
        self.shared().navigate(command)
    }
    fn history(&self) -> (bool, bool) {
        self.shared().history()
    }
    fn set_visible(&self, visible: bool) -> EngineResult<()> {
        self.shared().set_visible(visible)
    }
    fn focus(&self) -> EngineResult<()> {
        self.shared().focus()
    }
    fn set_area(&self, area: PageArea) -> EngineResult<()> {
        self.shared().set_area(area)
    }
}
