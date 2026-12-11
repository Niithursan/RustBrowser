//! The engine a tab's page is drawn by. A tab keeps its engine for its whole life.
//!
//! Only the system engine exists today; the own engine joins as a second variant.
//! Everything both share goes through [`ContentEngine`]; anything only WebView2 has
//! (extensions, find, zoom, print, sleeping, script calls) goes through
//! [`TabEngine::system`], so every such use already decides what a tab without it does.
use crate::engine::Engine;
use rust_browser::engine_api::{
    ContentEngine, EngineResult, HostIntegration, LoadTarget, NavigationCommand, PageArea,
};

pub enum TabEngine {
    /// WebView2.
    System(Engine),
}

impl TabEngine {
    /// The system engine, for features only it has; `None` for a tab drawn by
    /// another engine.
    pub fn system(&self) -> Option<&Engine> {
        match self {
            Self::System(engine) => Some(engine),
        }
    }

    /// The system engine of a tab a native test fixture opened itself, which is
    /// always one; the fixture fails if it is not.
    #[cfg(test)]
    pub fn web(&self) -> &Engine {
        match self {
            Self::System(engine) => engine,
        }
    }

    fn shared(&self) -> &dyn ContentEngine {
        match self {
            Self::System(engine) => engine,
        }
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
