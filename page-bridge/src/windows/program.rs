//! The two programs of ours that run locked down, and what differs between them.

/// A program that the browser starts locked down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// Reads and draws one page. One for each own-engine tab.
    Page,
    /// Fetches from real websites for all own-engine tabs of the browser.
    Network,
}

/// Something a container may do beyond what every one may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Permission {
    pub(super) name: &'static str,
    /// Windows makes it out of the name.
    pub(super) sid: &'static str,
}

/// Exactly what the network process needs, measured for issue #193. The last two
/// are there for one thing: without either, Windows cannot ask whether a certificate
/// was withdrawn, says nothing about it, and the certificate counts as good.
const NETWORK: [Permission; 4] = [
    // To reach the internet, but not the local network.
    Permission {
        name: "internetClient",
        sid: "S-1-15-3-1",
    },
    // Windows Sockets do not work without it.
    Permission {
        name: "registryRead",
        sid: "S-1-15-3-1024-1065365936-1281604716-3511738428-1654721687-432734479-3232135806-4053264122-3456934681",
    },
    Permission {
        name: "lpacIdentityServices",
        sid: "S-1-15-3-1024-1788129303-2183208577-3999474272-3147359985-1757322193-3815756386-151582180-1888101193",
    },
    Permission {
        name: "lpacEnterprisePolicyChangeNotifications",
        sid: "S-1-15-3-1024-126078593-3658686728-1984883306-821399696-3684079960-564038680-3414880098-3435825201",
    },
];

impl Program {
    pub(super) const ALL: [Program; 2] = [Program::Page, Program::Network];

    /// Its file, beside the browser.
    pub fn file_name(self) -> &'static str {
        match self {
            Program::Page => "rust-browser-page.exe",
            Program::Network => "rust-browser-network.exe",
        }
    }

    /// Its hard limit: the most memory Windows may count for one process of it, its own
    /// and shared together. Its job refuses it more of its own; the memory check
    /// (`windows/memory.rs`) reads both every 10 ms and ends it past the limit.
    pub fn memory_limit(self) -> u64 {
        match self {
            Program::Page => 1 << 30,
            Program::Network => 256 << 20,
        }
    }

    /// All that its container may do. The browser confirms at every start that it is
    /// this, no less and no more.
    pub(super) fn permissions(self) -> &'static [Permission] {
        match self {
            Program::Page => &[],
            Program::Network => &NETWORK,
        }
    }

    /// Whether one of its processes may be ended because the computer's memory runs low.
    /// Ending the only network process would free little and cost every tab its loads.
    pub(super) fn makes_room(self) -> bool {
        self == Program::Page
    }

    /// What the name of each of its containers starts with; 32 random hex digits follow.
    /// The one container all page processes shared before (`RustBrowser.PageProcess`)
    /// does not match: another version may be using it.
    pub(super) fn container_prefix(self) -> &'static str {
        match self {
            Program::Page => "RustBrowser.Page.",
            Program::Network => "RustBrowser.Network.",
        }
    }

    /// What Windows calls its containers.
    pub(super) fn container_title(self) -> &'static str {
        match self {
            Program::Page => "Rust Browser page process",
            Program::Network => "Rust Browser network process",
        }
    }
}
