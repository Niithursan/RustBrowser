# Rust Browser

A web browser for Windows and Linux written in Rust. It has tabs, several windows,
private windows, separate profiles, bookmarks, history, downloads and a built-in ad
blocker. Websites are shown by the system's web engine: Microsoft WebView2 on
Windows and WebKitGTK on Linux, through [Wry](https://github.com/tauri-apps/wry)
and [winit](https://github.com/rust-windowing/winit).

Rust Browser is young. It is meant for everyday browsing, but it is not yet a
replacement for Firefox or Chrome: read [Known limitations](#known-limitations)
before relying on it.

**Latest release: [v0.23.0](https://github.com/Niithursan/RustBrowser/releases/latest)**
(2026-11-27), the first with Linux packages. v0.24.0 is a release candidate, not yet
published: this page already describes it, while the download commands below are for
v0.23.0. What changed in each version is in [CHANGELOG.md](CHANGELOG.md).

## Download

Download Rust Browser only from this repository's
[Releases page](https://github.com/Niithursan/RustBrowser/releases). Each release
has these files, each with a `.sha256` file to check it against:

| System | File |
| --- | --- |
| Windows 10 or 11, x64 | `rust-browser-v<version>-windows-x64-setup.exe` (Setup), or `rust-browser-v<version>-windows-x64.zip` (portable) |
| Ubuntu 24.04 or newer, Debian 13 or newer (x86-64) | `rust-browser-v<version>-linux-amd64.deb` |
| Arch Linux (x86-64) | `rust-browser-v<version>-arch-x86_64.pkg.tar.zst` |

The builds are **not signed**, and there is no automatic updater: to update,
install the newer release the same way. Files attached to CI runs are test builds,
not releases.

### Windows

You need the **Microsoft Edge WebView2 Runtime** (already on most Windows 11 PCs)
and the **Microsoft Visual C++ v14 Redistributable (x64)**. Setup checks that both
are present; it does not install them.

1. Download the Setup file and its `.sha256` file.
2. Check the download in PowerShell, in the folder where you saved both. The two
   values must be the same:

   ```powershell
   (Get-FileHash .\rust-browser-v0.23.0-windows-x64-setup.exe -Algorithm SHA256).Hash.ToLowerInvariant()
   Get-Content .\rust-browser-v0.23.0-windows-x64-setup.exe.sha256
   ```

3. Run Setup. It installs for your Windows user only and needs no administrator
   rights. Windows SmartScreen warns that the publisher is unknown, because the build
   is unsigned: choose **More info**, then **Run anyway**, but only after the check
   above matched.

Installing a newer Setup over an older version keeps your profiles, bookmarks,
history, open tabs and settings. The portable ZIP needs no installation: extract it
and run `rust-browser.exe`. Upgrading, uninstalling and the portable copy are covered
in [INSTALL_WINDOWS.md](INSTALL_WINDOWS.md). Only Windows 11 has been tested.

### Ubuntu and Debian

```bash
sha256sum -c rust-browser-v0.23.0-linux-amd64.deb.sha256   # must print OK
sudo apt install ./rust-browser-v0.23.0-linux-amd64.deb
```

apt also installs WebKitGTK and the other libraries the browser needs. Rust Browser
then appears in your applications. Remove it with `sudo apt remove rust-browser`.

The `.deb` is built on Ubuntu 24.04 and depends on `libc6 (>= 2.39)`, so it does not
install on Debian 12 (bookworm) or Ubuntu 22.04. On those, build it from source
instead (see [Build from source](#build-from-source)); that needs WebKitGTK 2.40 or
newer and has not been tested there.

### Arch Linux

```bash
sha256sum -c rust-browser-v0.23.0-arch-x86_64.pkg.tar.zst.sha256   # must print OK
sudo pacman -Syu
sudo pacman -U rust-browser-v0.23.0-arch-x86_64.pkg.tar.zst
```

Update the system first: the package is built against the Arch libraries of its
release day. It installs as `rust-browser-git`, the same name as the package
[`packaging/linux/arch/PKGBUILD`](https://github.com/Niithursan/RustBrowser/blob/main/packaging/linux/arch/PKGBUILD) builds, so either
replaces the other. Remove it with `sudo pacman -R rust-browser-git`. If a later Arch
update breaks it, build the package again from the PKGBUILD.

### Where your data is kept

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\RustBrowser\v0.1` (other profiles in its `profiles` folder) |
| Linux | `~/.local/share/rust-browser/v0.1` (or `$XDG_DATA_HOME/rust-browser/v0.1`) |

It stays when you upgrade or uninstall. Set `RUST_BROWSER_PROFILE` to use another
folder.

## What it does

- Tabs (along the top or down the side), pinned and sleeping tabs, and up to 8 normal
  windows per profile, all restored after a restart or crash.
- [Profiles](#profiles) for your own roles (personal, work, school), each with its own
  sign-ins, history, bookmarks, passwords, extensions and settings.
- [Private windows](#private-browsing) with temporary storage that is removed when
  they close.
- A [built-in ad blocker](#extensions-and-ad-blocking), on from the start: uBlock
  Origin on Windows, and hBlock's list of ad, tracking and malware domains on Linux.
- An address field that completes sites you have visited and suggests pages from your
  history and bookmarks; nothing you type leaves the device before Enter.
- A new-tab page with a clock, site tiles, recent pages and wallpapers, or a picture
  of your own.
- [Bookmarks and history](#bookmarks-and-history), a bookmarks bar,
  [bookmark import](#importing-bookmarks) from Firefox, Chrome or Edge,
  [downloads](#downloads), find in page, zoom and print.
- [Saved passwords and form filling](#passwords-and-autofill), off until you turn
  them on, and [site permissions](#website-permissions) you can review and revoke.
- Can be set as the default browser on Windows and Linux.

## Known limitations

- Builds are unsigned and there is no automatic updater.
- Websites are rendered by WebView2 or WebKitGTK, not by an engine written in Rust.
- Each extension can read and change every website you open. On Windows only the
  panel of an extension that blocks requests opens (from the shield); on Linux
  extensions cannot run at all, and only their blocking rules are used (see
  [Linux differences](#linux-differences)).
- Saved passwords cannot be edited, copied with a button or exported yet. On
  Windows, passwords WebView2 saved before Rust Browser kept its own cannot be
  moved over.
- No sync, reader mode or translation.
- Tested on one Windows 11 PC and on Ubuntu 24.04; other hardware, languages, screen
  readers and display setups have had limited testing. Windows 10, Arm computers and
  other Linux distributions are untested.

Each release's notes list its own known limitations.

## Reporting problems

- **Bugs:** open an issue. Do not include passwords, cookies, personal browsing
  addresses or profile files.
- **Security problems:** report them privately: open this repository's **Security**
  tab and choose **Report a vulnerability**. Please do not use public issues for
  them. See [SECURITY.md](SECURITY.md).

## Build from source

The source needs Rust (the version in `rust-toolchain.toml`, installed by
[rustup](https://rustup.rs/)) and Internet access for Cargo's first download.

### On Windows

1. Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
   with **Desktop development with C++**, MSVC and a Windows SDK, and Rust's default
   `x86_64-pc-windows-msvc` toolchain.
2. Install the [Evergreen WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)
   if it is missing (Microsoft Edge being installed is not a substitute). Restart
   the terminal after installing tools.
3. In this folder:

   ```powershell
   cargo run --locked                                   # debug build
   cargo run --locked -- https://www.rust-lang.org/     # with a first website
   cargo build --locked --release                       # .\target\release\rust-browser.exe
   ```

A release build shows a Windows message if it cannot start; a debug build reports
to the console. Building Setup and the portable ZIP is described in
[INSTALL_WINDOWS.md](INSTALL_WINDOWS.md) and [RELEASING.md](https://github.com/Niithursan/RustBrowser/blob/main/RELEASING.md).

### On Linux

You need WebKitGTK 2.40 or newer and libsecret 0.19 or newer. On Ubuntu or Debian:

```bash
sudo apt-get install build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libsecret-1-dev
cargo run --release
```

To build and install it as a package instead:

```bash
# Ubuntu or Debian
cargo install cargo-deb --version 3.8.0 --locked
cargo build --locked --release && cargo deb --locked --no-build
sudo apt install ./target/debian/rust-browser_*.deb

# Arch Linux (builds the latest main from GitHub)
cd packaging/linux/arch && makepkg -si
```

A `.deb` built this way depends on the library versions of the system that built
it rather than Ubuntu 24.04's, which is the way to a package for an older release
such as Debian 12 (untested). The packages are described in
[packaging/linux/README.md](https://github.com/Niithursan/RustBrowser/blob/main/packaging/linux/README.md).

## Linux differences

Rust Browser has the same toolbar, tabs, windows, library, settings and session
files on Linux as on Windows. It runs on X11, and on Wayland through XWayland. It
has been tested on Ubuntu 24.04 (WebKitGTK 2.52) under Xvfb with Openbox and with
GNOME Keyring, and in a GNOME session in a virtual machine.

In a virtual machine without a graphics card, pages can stay blank. Start the
browser with `WEBKIT_DISABLE_DMABUF_RENDERER=1` (and, if that is not enough,
`WEBKIT_DISABLE_COMPOSITING_MODE=1`) to use WebKit's fallback renderer.

What differs from Windows:

- **Built-in ad blocker:** hBlock's list of about 420,000 ad, tracking and malware
  domains instead of uBlock Origin (see
  [Extensions and ad blocking](#extensions-and-ad-blocking)).
- **Extensions and the shield:** Add from folder takes the same unpacked extension
  (such as uBlock Origin Lite), but WebKitGTK cannot run extensions, so only its
  declarative blocking rules are used, compiled by WebKit into a content filter.
  Its scripts, panel and settings pages never run, and rules that replace scripts
  or hide page elements are left out. There is no blocked-request count. The
  shield's panel has a switch that turns blocking off for one site.
- **Passwords and form filling:** saved in your desktop keyring (GNOME Keyring,
  KWallet or another Secret Service), not by the engine. After you sign in, the
  key button in the address field offers to save the login. Saved logins and
  contact details are filled only when you choose them from that button.
  Without a running keyring nothing is saved.
- **Sleeping tabs:** WebKitGTK cannot freeze a page, so a sleeping tab's page is
  closed and loads again, where it was, when you select it.
- **Default browser:** Settings > System > Make default browser makes the browser
  the default for web links. An installed package's launcher is used as it is;
  a browser run from elsewhere first adds a launcher and its icon to your
  applications. On Windows that button opens Windows Settings instead.
- **Not tested:** camera and microphone requests (no devices in the test
  container).

## Layout

The tab strip runs along the top. Each tab is a card with the page's icon, its title
and a close button; the selected card is joined to the toolbar below it and marked
with an accent line along its top edge. Tabs share the strip equally: each is up to
240 pixels wide and all shrink together before the strip scrolls, so a page changing
its title never moves the other tabs. A long title fades out at the card's edge. After
you close a tab with its close button, the other tabs keep their width until the
pointer leaves the strip, so you can close several in a row without aiming again. The
+ button and the all-tabs button (⌄, the list of every tab) follow the last tab, with
scroll buttons before them when tabs overflow. A pinned tab is a small card showing
only the page's icon and has no close button. Middle-click closes any tab, pinned
ones included. Right-click a tab (or press Shift+F10 on it) for its menu: Duplicate,
Pin or Unpin, Move left or right, Close tab, Close other tabs (pinned tabs stay) and
Reopen closed tab. The selected tab always keeps room for its title. A tab shows small
icons when it is loading or asleep; hovering it shows its title, with its state on the
next line.

The toolbar row holds back, forward, reload (stop while loading) and home, then the
address line. At its start, the site-information badge shows the connection: a small
lock on an encrypted page, a turning arc while a page loads (the address beside it
never moves), and a word (Not encrypted, Not connected, Browser page) when there is
something to read. At its end, the star bookmarks the page and, while the built-in
ad blocker or an extension you added that can block requests is on, the shield shows
ad blocking (below). The Menu (⋮) at the far right holds everything else, in labelled groups: New
(new tab, new window, new private window, reopen closed window), This page (find,
zoom with the current percentage, print), This tab (pin, keep awake, reopen closed
tab), Library (bookmarks, history, downloads) and then Settings, Profiles…,
Extensions…, the list of keyboard shortcuts and Exit. Each item shows its keyboard shortcut at the right.
Up and Down move through the items, Home and End jump to the first and last.

The menu, the site-information badge, the star, the shield and each folder on the
bookmarks bar open a **dropdown** under their button. While one is open the page behind
it stays live and undimmed (video keeps playing); over the new-tab page or Settings the
panel is dimmed. Press Escape, click the page or click its button again, or choose an
item that goes somewhere, and the dropdown closes. Another dropdown's button
switches straight to that dropdown.

- **Site information** shows whether the connection is encrypted, the site's origin
  (collapsing subdomains first on narrow bars so the registrable domain stays visible)
  and what that means, with a button that opens Settings at Privacy & security.
- **Star** (or Ctrl+D) fills in the theme's accent colour when the current page is
  bookmarked; clicking it saves the page or opens its bookmark to rename it, choose
  its folder, remove it, or open All bookmarks.

The **shield** appears at the end of the address line while the built-in ad blocker
is on, or once you add an extension that can block requests. When the blocker has
its own toolbar panel (the built-in uBlock Origin on Windows, for example), clicking
the shield in a normal window opens that panel under it, acting on the current page: turn the blocker off or change its
filtering mode for this site, remove an element, create a custom filter. Escape, a
click anywhere else, a second click on the shield or another tab closes it, and a
website it opens arrives in a new tab. Extension pages such as the blocker's own
dashboard (the gear) do not open yet: browser tabs show only websites. Right-click
the shield (or click it when the extension has no panel) for its details: a dropdown
listing the extensions that are on and whether each asks to block
requests, and how many requests were blocked on the current page, with that number
on the shield itself. The number comes from WebView2's own network events, only in
normal windows while you have added an extension of your own and **Count blocked requests**
(Settings > Extensions, on by default) is on; turned off, no page listens
for blocked requests at all. WebView2 does not say which
extension, or whether the engine itself, blocked a request; requests inside frames
from other sites are not counted; and Rust Browser itself cannot turn blocking off for
one site on Windows (the extension's own panel can). The built-in uBlock Origin is never
in this number: WebView2 reports the requests it stops like any cancelled request, so
they cannot be told apart; its own panel (click the shield) shows what it blocked. In
a private window the shield's details say whether the built-in ad blocker runs there;
nothing is counted.

**Bookmarks, history and downloads** open in a library column at the right of the
page or the new-tab page, which shrinks and stays usable. Ctrl+Shift+B shows or hides
it; Close in the column closes it. Drag its left edge, or focus the edge and use Left
and Right, to make it 260 to 640 pixels wide; the width lasts for that window until
you exit. Settings still fills the window.

**Settings > Appearance > Show tabs down the side** (off by default) moves the tab
list into a column at the left of every open window. It has the same actions as the
strip: select, close, pin, drag to reorder, + New tab, Ctrl+Tab and the arrow keys
(Up and Down as well as Left and Right). Private windows follow this one setting
from normal windows, read-only: they read nothing else from the normal profile,
cannot change it, and never write settings. In fullscreen the page takes the whole
screen: no toolbar, tab column or library.

There is no status line under the toolbar: the thin bar at the bottom of the toolbar
shows loading, reload turns into stop while a page loads, and WebView2 shows its own
error page when a site cannot be reached. Screen readers still hear navigation
failures. The keyboard shortcuts are listed in Menu (⋮) → Keyboard shortcuts and in the
tooltip of the address field.

Tab and bookmark icons come from WebView2 or imported bookmark HTML files as validated
raster `data:image/...` payloads checked by the browser (bookmarks without a saved icon
show a crisp letter monogram chip until visited or re-imported); the toolbar never loads
anything from a website. All chrome icons are drawn for this project. The five themes (Dark, Black, Slate, Plum, Light),
Windows high contrast and reduced motion are supported as before. The tab strip merges
into the top of the window with Minimize, Maximize/Restore and Close buttons flush at
the top-right edge (`#tabrow`, `#nav` in vertical-tabs mode, or `#library-caption` when
the library sits beside `New tab`), while preserving Windows 11 rounded corners,
theme-coloured window borders, Aero Snap, title-strip dragging, double-click to
maximize, system context menu and Narrator. Drag any edge or corner of a restored
window to resize it: the left, right and bottom edges use Windows' own invisible
resize borders just outside the window, like other apps, and the top edge uses a
thin strip at the top of the tab strip.

## Controls

| Action | Control |
| --- | --- |
| Open a website | Address field, then Enter |
| Bookmark the current page | Star at the end of the address line, or Ctrl+D |
| Choose the search engine | Menu (⋮) → Settings → Search |
| See every keyboard shortcut | Menu (⋮) → Keyboard shortcuts, or hover the address field |
| Ad blocking: extensions on and requests blocked | Shield at the end of the address line |
| Blocker's own panel (per-site switch, element zapper) | Click the shield (when the extension has a panel) |
| Manage extensions | Right-click the shield → Manage extensions, or Menu (⋮) → Settings → Extensions |
| Library beside the page | Ctrl+Shift+B, or Menu (⋮) → Bookmarks, History or Downloads |
| Tabs down the side | Menu (⋮) → Settings → Appearance → Show tabs down the side |
| Bookmarks bar | Under the address line; Menu (⋮) → Settings → Appearance → Show bookmarks bar |
| Focus/select address | Ctrl+L, Alt+D, F6 |
| Back / forward | Buttons or Alt+Left / Alt+Right |
| Reload | Button, Ctrl+R or F5 |
| Stop | × button or Escape (in an own-engine tab Escape closes an open find bar first) |
| Find in the visible website | Ctrl+F or Menu (⋮) → Find in page; uses WebView2's native find bar, or in an own-engine tab the browser's own |
| Next / previous match in an own-engine tab | F3 or Enter / Shift+F3 or Shift+Enter |
| Zoom in / out | Ctrl+plus (or Ctrl+equals) / Ctrl+minus, Ctrl+wheel over content, or Menu (⋮) → Zoom + / Zoom - |
| Reset zoom | Ctrl+0, Menu (⋮) → Reset zoom (100%), or the percentage/reset button shown away from 100% |
| Print preview | Ctrl+P or Menu (⋮) → Print; choose output and confirm in WebView2's preview, or cancel |
| Home | Home button or Alt+Home → local new-tab page |
| New tab | + button or Ctrl+T |
| Close active tab | Ctrl+W or Ctrl+F4 (last normal tab opens Home; last private tab closes its window) |
| Close a specific tab | Its × button |
| Reopen the last closed tab | Ctrl+Shift+T (this window only; up to 16; the address is reloaded, page state is not restored) |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab or Ctrl+PageDown / Ctrl+PageUp (wraps around) |
| Select a tab | Click its title, or Ctrl+1 to Ctrl+8 by position; Ctrl+9 selects the last tab |
| Reorder tabs | Drag a tab, Menu (⋮) → Move left/right, or Ctrl+Shift+PageUp/PageDown |
| Pin/unpin active tab | Menu (⋮) → Pin tab, or Ctrl+Shift+P |
| Navigate focused tab strip | Left/Right, Home/End; Tab reaches the selected tab |
| Find an overflowed tab | All-tabs selector or tab-strip scroll buttons |
| Prevent active tab sleeping | Menu (⋮) → Keep awake (saved per normal tab) |
| Focus webpage from toolbar | F7 |
| Bookmark current page | Ctrl+D |
| Bookmark manager | Menu (⋮) → Bookmarks, or Ctrl+Shift+O |
| Import bookmarks from another browser | Menu (⋮) → Settings → Import → Import bookmarks… (an exported bookmarks HTML file) |
| Import passwords from another browser | Menu (⋮) → Settings → Import → Import passwords… (an exported passwords CSV file) |
| See, search or delete saved passwords | Menu (⋮) → Settings → Passwords |
| Save and fill passwords / fill in forms | Menu (⋮) → Settings → Privacy & security → Passwords and forms (both off by default) |
| Browsing history | Menu (⋮) → History, or Ctrl+H |
| Download manager | Menu (⋮) → Downloads, or Ctrl+J |
| New window | Menu (⋮) → New window, or Ctrl+N (up to 8 normal windows) |
| Close this window | Its close button or Alt+F4 (other windows stay open; the last one exits) |
| Reopen a closed window | Menu (⋮) → Reopen closed window (this run only) |
| Close every window | Menu (⋮) → Exit (all of them return at the next start) |
| New private window | Menu (⋮) → Private window, or Ctrl+Shift+N |
| Cut, copy, paste or select all in the address field | Right-click the address field, or the menu key |
| Choose Rust Browser as the default browser | Menu (⋮) → Settings → System → Make default browser (opens Windows Settings) |
| Privacy and security | Site-information badge at the start of the address line, Menu (⋮) → Settings → Privacy & security |
| Move through toolbar | Tab / Shift+Tab |

Find, zoom and print apply to the visible website, including in a private window,
and do not operate on local browser panels; for own-engine tabs see
[The own engine](#the-own-engine-in-development). Zoom is held by each open website tab's
WebView2 controller, with no Rust Browser session/database persistence; new and
recreated controllers start at 100%. WebView2 navigation may change its factor,
and the toolbar always reads the current value. Older runtimes missing the
Find/print APIs show an update/retry error. Printing can create lasting output
even from private browsing. Actual printer/PDF output is not part of validation.

Bare domains receive `https://`. Explicit `http://` supports local development.
Words and phrases are searched with the selected provider. Menu (⋮) → Search with
chooses Google (default), DuckDuckGo or Bing and saves that choice automatically.
Queries are URL-encoded; active schemes and embedded credentials remain blocked.
Inputs resembling a domain or localhost address are treated as URLs. Single-label
intranet hosts require an explicit `http://` or `https://` prefix. HTTP is not upgraded automatically when typed
explicitly. The connection indicator shows the engine's current scheme and origin.
Open it for details. HTTPS encrypts the connection; it does not vouch for a site.
HTTP traffic is not encrypted. Loading and failed navigations show separate messages.
Website navigation, redirects, fragments and History API changes
update the address field. Editing the field pauses updates until focus leaves it.
Back/forward use WebView2's actual history, rather than a separate Rust URL list.

**Suggestions while typing.** As you type, the address field completes a site you
have visited before (type `you` and `tube.com` appears selected after it; Enter
opens that site, and Backspace or Escape removes the completion). A list under the
field shows what Enter does first (open the site, open the address or search),
then up to six matching pages from your history and bookmarks, ranked by how often
and how recently you visited them; bookmarks count extra. Up and Down pick a row,
Enter or a click opens it, and Escape closes the list. Suggestions come only from
the library on this device: nothing you type is sent anywhere before you press
Enter. Private windows have no history, so they only offer the search or address.

Text without spaces that looks like `name:password@host` is never searched, so that a
typed password does not reach the search engine. It is refused, unless it is also an
ordinary address: `name:12/secret@host` opens the server `name` at port 12, as
`localhost:8080/@page` has to. The list offers no search for it either.

Native WebView2 navigation errors are announced to screen readers, and WebView2
displays its built-in network and certificate error pages. Invalid input and blocked
schemes show a notice. No certificate validation bypass is installed. An HTTP error
response such as 404, 429 or 500 is a completed navigation: the site's own page is
shown, and it is not counted as a connection failure. A navigation that
turns into a download, or a page link to an app address such as `mailto:`, leaves
the current page and its status unchanged; a blocked app link shows a notice.

## Data and boundaries

Cookies, site storage and cache persist in `%LOCALAPPDATA%\RustBrowser\v0.1\content`.
The toolbar has its own `toolbar` profile folder. The existing v0.1 folder is reused
to preserve normal cookies and data on upgrade. Saved passwords, when you turn them
on, are kept by Rust Browser in `logins.json` in the profile's folder, each one
encrypted by Windows for your account; form data for contact details is kept by
WebView2 in the `content` folder (see [Passwords and autofill](#passwords-and-autofill)).
Each [profile](#profiles) has its own folder; private windows use separate
temporary storage. Close every instance before manually removing a profile folder.

### Windows

Every normal window of a profile shares that profile: cookies, site data, bookmarks, history,
downloads and settings are the same in all of them. Each window has its own tabs,
toolbar, closed-tab list (Ctrl+Shift+T reopens only that window's tabs), notices
and panels, and its own taskbar and Alt+Tab entry. At most 8 normal windows can
be open; asking for a ninth shows a notice in the current window. Up to 64 tabs
can be open in each window.

Closing one of several windows hides it at once and removes it from the saved
session; its pages are destroyed a few seconds later, like closed tabs. Until
Rust Browser exits, Menu (⋮) → Reopen closed window brings back the most recently
closed window with its tab addresses and pins, in the same order. Titles,
keep-awake choices, back/forward history and page state are not restored, and the
list is kept in memory only (up to 8 windows). Clearing browsing data empties it
and closes every other window first.

Closing the last window, or Menu (⋮) → Exit, ends the browser. At the next start
every window that was open returns with its tabs, the one used last in front.
After a crash the next start restores the windows from the last save.

Permission prompts appear only for the selected tab of the focused window. An
engine restart rebuilds the pages of every window; a toolbar failure is
recovered in its own window only.

### Links from other apps and a second launch

Other apps and Windows pass links on the command line. Rust Browser opens only
explicit `http://` and `https://` links from them, never searches, guesses hosts,
user names or passwords, `file:`, `javascript:` or `data:` addresses, and never
local `.htm` or `.html` files. Links from other apps open in a normal window. A
command line with an unknown option or text that is not valid is refused with a
message before anything opens.

If a normal window of the chosen profile is already running, a second launch
hands its links to that profile's window used last, which opens them as tabs and comes to the front; started with
no link, it asks the browser for a new window (or shows the 8-window notice).
Nothing else can be requested, and no second process is started on the same
profile. If the running window is starting, closing, busy or
not responding, the second launch waits up to six seconds and then explains what
happened. After a crash the next launch simply takes over the profile. The channel
is private to your user account and Windows session; see SECURITY.md for its
protections.

`session.json` stores, for every open normal window, tab URLs, bounded titles,
order, pinned/keep-awake state and the active tab, plus favorites, theme and search/performance settings in **plain text**
inside this profile. URLs may contain sensitive paths, queries or tokens. No URL log
or page content is saved by the Rust session layer. Keep the profile private and out
of Git; OS account permissions protect it, not application encryption. Session saves
are coalesced on a background thread, atomically replaced and flushed on normal exit.
A profile lock prevents current browser instances from overwriting the same session.
Do not run v0.1 against the same profile simultaneously.

By default, restart restores every normal window's tab URLs and active tab. Settings
(Privacy & security → History and sessions) can disable URL retention while preserving search and history preferences. An optional command
line URL opens an additional tab. Back/forward history, form data, scroll position and
page JavaScript state are not restored after restarting the application. Up to 64 live
tabs are supported in each window. Hidden tabs retain their engines; eligible tabs can sleep as
described below. Invalid, oversized or unsupported session files are
backed up as `session-invalid-*.json`, with a visible recovery notice. Disk-write
failures show a notice; check disk space and profile permissions before exiting.

Use a separate profile for testing:

```powershell
$env:RUST_BROWSER_PROFILE = Join-Path $PWD 'test-profile'
cargo run --locked
```

The toolbar is local embedded HTML in a separate child webview. Only it receives a
Rust IPC command bridge. Remote sites receive **no application IPC bridge or injected
application scripts**. Toolbar navigation is restricted to its exact bundled data
URL; remote content navigation is limited to HTTP(S) and a neutral `about:blank`
page used for the local new-tab content surface and data clearing. The native external-scheme handler blocks OS app launches. Address entry rejects
embedded credentials and active schemes such as `javascript:`, `data:` and `file:`.
Unsupported permissions are denied. HTTP(S) downloads require destination selection.
Wry's default extra browser arguments are replaced with an empty argument string to
retain the Runtime's default security features. Media autoplay is disabled.

Runtime-marked user-initiated HTTP(S) and blank popup requests open a linked tab in
the same window and browsing mode. Native opener relationships and `noopener` rules
are preserved. See compatibility limits below. There are no
extensions, sync or full crash recovery. Threat protections and compatibility
need a dedicated review before everyday browsing. Runtime behavior remains dependent
on Microsoft's installed WebView2 version and policy.

## Sleeping tabs and local new-tab page

Eligible background tabs use WebView2's optional `TrySuspend` API after two minutes.
Select a sleeping tab to resume its existing view and JavaScript document. Sleep does
not discard/reload views, and a runtime refusal leaves the tab awake. A failed resume
shows a notice and a **Wake tab** retry; unsupported APIs disable sleeping for that
view. The runtime chooses how much memory it can release; shared renderer processes
and storage remain. Sleeping is not a privacy boundary.

Active, pinned, Keep awake, loading and granted-permission tabs are protected. Any
active download, pending permission prompt or data-clearing operation blocks automatic
sleeping across the window. Audio is queried through WebView2; its own suspension
heuristics also apply. Grants conservatively protect a document until navigation.
Arbitrary live-site work cannot be completely inferred: use **Keep awake** for live
dashboards, calls, uploads or other important background work. In **Settings → Background tabs**,
turn off **Let inactive tabs sleep** to resume sleeping tabs and
disable automation, or change the delay. Pinning also protects a tab. Performance
preferences are separate from permission and privacy decisions.

Home and new tabs show bundled local UI: a large clock with a greeting and the date,
the search field, then a row of site tiles, recent pages and quick access to bookmarks.
The tiles are your favorites (up to twelve named HTTP(S) sites) followed by the sites
you visited most in the last 90 days, ten tiles in all; a private window shows only
its favorites. Recent pages are **off by default**; turned on, the three latest
different pages show as cards with their site and time. They follow the history
recording rules and are unavailable in private windows.
Each favourite is a tile with its site's icon, saved when a tab shows the favourite's
own page (another page of the same site only fills a missing icon), or the first
letter of its title; a most-visited site uses a bookmark's icon from that site, or
its first letter. Icons are PNG images of at most 8 KiB kept with the favourite;
a larger icon is not kept and the tile shows the letter. The page's **Background**
(Plain, Dusk, Glow, Panels; the drawn wallpapers Aurora, Dunes, Horizon and Contours,
each in a dark and a light version that follows the theme; or **Your picture**),
**Theme** and **Show recent pages** open under **Customize page**, and the **+** tile
(Add favorite) opens the form to save a site. **Choose picture…** takes a PNG, JPEG
or WebP of at most 6 MB from your computer; it is checked by its contents and copied
into the profile folder as `newtab-image`, and a private window can show it but not
change it. Theme and background can also be changed in Menu (⋮) → Settings → Appearance.
Favorite titles/URLs and themes are saved in normal settings independently of session
URL retention. Private favorites, themes, pins and tab order last only for that window
and never read the normal session. No background image is fetched: the wallpapers are
drawn by the page itself and your picture is read from the profile folder.

The local page lives in the trusted toolbar view, separately from the ordinary content
view. Its internal `rust-browser:new-tab` marker is never accepted as a website URL;
remote sites still receive no privileged IPC. The connection indicator says **LOCAL**
there because no website connection is established.

See [benchmarks/README.md](https://github.com/Niithursan/RustBrowser/blob/main/benchmarks/README.md) for reproducible Windows measurement
instructions, measured results and their limits. Performance results describe the
documented synthetic workload, not general website or everyday-browser performance.

## Experimental Servo foundation

v0.11 makes no Servo changes. Experimental source-build and sandbox failures
remain documented; they do not describe production WebView2 validation.

The v0.10 investigation adds [LPAC diagnostics and scoped synthetic IPC](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/isolation/DIAGNOSTICS_V010.md),
resource/failure tests, native fixture input observations and repeated numeric
samples. The [rendering assessment](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/SECURE_RENDERING_V010.md)
records the WGL/Win32k blocker: no real Servo renderer has been contained.
See the [validation record](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/VALIDATION_V010.md) and
[threat model](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/isolation/THREAT_MODEL.md). Production package
version remained 0.8.0 during that research; arbitrary Servo content remains blocked.

Normal Rust Browser tabs use WebView2. v0.8 adds a standalone Windows executable
that embeds one Servo view and opens two built-in local fixtures. Its separate
source build uses a pinned Servo checkout, toolchain, lockfile, and output directory.
The production Cargo build and browser profile formats stay independent.

Follow the [Windows source-build procedure](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/SOURCE_BUILD.md) to
build the upstream example, compile the embedder, and run the fixture and shutdown
checks. The [validation results](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/EMBEDDER_RESULTS.md) document
the actual GUI checks, measurements, and security limits. The v0.7
[official servoshell procedure](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/README.md) is still available.

Keep the embedder on its bundled fixtures. The pinned Servo revision lacks a
supported Windows content-process sandbox. Each run creates a fresh profile and
can leave files behind. The host exposes no Rust Browser IPC and denies navigation
outside the fixtures. Keep real accounts, files, and profiles out of the experiment.
See [Security](SECURITY.md) for the exact scope.

## Compatibility and recovery

Popup tabs use the opener's exact native environment/profile. Native same-origin
rules still apply; `postMessage`, shared cookies and script-created tab closure work
in the controlled authentication fixture. Closing the active popup returns to its
opener when it still exists. Requests not marked user initiated by WebView2 are
blocked. Popup sizes/positions are not honored because popups are tabs. Opener and
JavaScript relationships are not restored across application restarts. Real OAuth
providers can restrict embedded browsers, third-party cookies or popups; no provider
or personal-account compatibility guarantee is made. External OS-protocol callbacks
remain blocked, and certificate validation is unchanged.

Native observation adds conservative protection for non-read HTTP methods, media
requests and WebSocket contexts **when reported by the Runtime**, including supported
worker request sources. It reads only method/context classifications, retains a
boolean, and does not read request bodies or log URLs. Protection lasts until the
tab closes, so a completed upload or past media request can keep a tab awake. Linked
popup pairs and pending requests are also protected. If request observation is
unavailable, automatic sleeping is disabled for that view. Not every stream, upload,
worker, WebSocket or WebRTC operation is observable: use **Keep awake** for live work,
especially generated/muted media or calls. Private views use the same conservative
policy within their isolated context.

HTML fullscreen (a video's full-screen button, for example) fills the whole monitor,
taskbar included and even from a maximized window, with the page alone: the toolbar, tab column and library are hidden until it ends.
For its first four seconds a notice at the top names the site ("www.youtube.com is
now full screen - Press Esc to exit"), so a page cannot pass itself off as the
browser. Escape always reaches the page and leaves fullscreen; a shortcut that opens a
dropdown or panel brings the toolbar back over it. A renderer failure shows an actionable error on that tab; Reload recovers
it. If the shared WebView2 browser process ends, every tab's view is rebuilt and its
address reloaded automatically, keeping tab order, pins and the selected tab; a
notice says so. After three such restarts within two minutes the browser stops
restarting the engine and asks to be restarted. Recovery loses unsaved forms,
JavaScript state, page history within the tab, popup opener links and unfinished
downloads. GPU, utility and frame helper failures are left to WebView2, which
restarts them itself.

The toolbar runs in its own WebView2 engine, separate from webpages. If that engine
or the toolbar's page process ends, the toolbar is rebuilt within about half a
second and a notice says so; open tabs and their pages are not touched. After three
such restarts within two minutes a message asks you to close and reopen the browser.

Closing a tab hides its view immediately and destroys it one second later, and
closing the window hides it and exits one second later. Destroying a view that was
visible a moment earlier crashed the WebView2 browser process on some pages.
Starting Rust Browser while a normal window already uses the same profile hands
any link to that window (see "Links from other apps" above). A second normal window
is not supported yet.
After a long event-loop pause the browser resumes pending/sleeping views and delays
new sleep attempts. This guard was tested with an injected timing gap; physical
Windows sleep/wake remains a separate validation task.

A valid committed session wins over a leftover temporary save. If the main session
is missing or corrupt, a valid `session.json.tmp` can be recovered. Invalid files are
preserved under unused recovery names. Access and other I/O errors fail visibly
instead of resetting the profile. SQLite remains transactional with the existing
schema. Process-termination tests cover committed snapshot recovery and rollback of
an uncommitted SQLite transaction; this does not establish recovery from every OS,
storage-device or power failure.

See [validation/README.md](https://github.com/Niithursan/RustBrowser/blob/main/validation/README.md) for controlled fixtures, the
compatibility matrix, and repeatable 30–60 minute interactive and automated procedures.

The public survey is manual (`validation/site-survey.ps1`), uses disposable
profiles and saves any downloads inside that test profile. It does not enter
credentials or grant real permissions. `validation/interrupted-install.ps1` is a
separate manual installer timing sweep, not a power-loss/full-disk test. The optional
`validation/accessibility-uia.ps1` needs an interactive desktop and stops if its
window loses foreground. Its synthetic Windows input and UIA names are distinct
from spoken screen-reader, physical keyboard/IME and real display-scale checks.
These procedures are not background CI workloads; native controlled regressions
remain in CI. Do not use real profiles or the production installer identity for tests.

## Profiles

Profiles keep different people or roles apart on one computer. Each profile has its
own sign-ins, cookies and site data, history, bookmarks, saved passwords and form
data, extensions, open tabs and settings, and runs in its own windows. Nothing is
shared between profiles.

- **The profile button** is the round avatar (the profile's initial on its colour)
  left of the menu button (⋮), shown once there is more than one profile (add the
  first extra profile in Settings → Profiles). It names this window's profile and lists the others:
  choose one to open it in its own window, or choose **Add profile** to create one
  and open it. **Manage profiles** opens Settings → Profiles.
- **Settings → Profiles** lists every profile. **Edit** changes a name (up to 40
  characters, each name used once) or colour, **Open** opens another profile, and
  **Delete** removes another profile and all of its data after you confirm. The
  profile of the window you are in and the Default profile cannot be deleted, and a
  profile that is open in another window is refused until its windows are closed.
- **Who's browsing?** When there is more than one profile, starting Rust Browser
  shows a picker: choose a profile, add one, or close the picker to open nothing.
  Links from other apps skip the picker and open in the profile used last, and a
  private window from the command line also uses the profile used last.
- With more than one profile, window titles (taskbar, Alt+Tab) end with the
  profile's name.
- **Private windows** belong to the profile they were opened from (Ctrl+Shift+N in
  a Work window opens a Work private window) but still share nothing with it; they
  have no profile button and cannot manage profiles.

Your existing data is the **Default** profile and stays where it was. Other profiles
are stored in `profiles\<id>` inside it (for example
`%LOCALAPPDATA%\RustBrowser\v0.1\profiles\p2`), and the list of profiles is
`profiles\profiles.json`. `rust-browser.exe --profile=<id>` opens a profile
directly; ids are `default` or `p` followed by a number, as shown in that file. At
most 16 profiles can exist.

## Private browsing

Use **Private window** or **Ctrl+Shift+N**, or run `cargo run --locked -- --private`.
Each clearly labelled private window runs separately in its own temporary profile
folder (`private-contexts` in the profile), and refuses to load any website unless
its pages' WebView2 profile is in that folder. On Windows this is an ordinary
WebView2 profile rather than WebView2's InPrivate mode, because WebView2 never runs
extensions in InPrivate profiles: while a private window is open, its cookies, cache
and site storage are written to that folder, which is removed when the window
closes. The built-in uBlock Origin and the extensions you added (and left on) in a
normal window run in private windows too, added again each time one opens. Its tabs
share that window's temporary profile. Private windows do not share cookies, cache
or site storage with normal tabs or with other private windows. No private session store is opened;
history is not recorded and temporary permission decisions are kept in memory.
Normal bookmarks are unavailable in private windows and remain unchanged.

Closing the window releases its views and attempts to remove its temporary directory.
On a later launch, the browser makes a best-effort attempt to remove abandoned
private directories. It does not remove live windows' data. Runtime files can remain
temporarily locked or survive an abrupt exit until a later cleanup succeeds.
Private mode does not provide anonymity or hide activity from sites, network observers,
Windows, or other software. Downloads and their metadata can remain on disk.

## Passwords and autofill

Menu (⋮) → Settings → Privacy & security → **Passwords and forms** has two switches:

- **Save and fill passwords**: after you sign in on an HTTPS site (or a site on this
  computer), the key button in the address field asks whether to save the login:
  **Save**, **Never for this site** or **Not now**. On a sign-in page where a login
  is saved, the key button lists it, and Rust Browser fills it only when you choose
  it there. Pages are never filled by themselves.
- **Fill in forms automatically**: on Windows, WebView2 suggests and fills addresses
  and other contact entries you typed before; on Linux, the key button fills saved
  contact details.

Both are off for new profiles and for profiles from earlier versions. WebView2
itself turns form autofill on by default; Rust Browser turns it off until you opt
in. A change applies at once to every open tab in every window, and to tabs,
windows and popups opened later and to pages rebuilt after an engine restart.
Private windows never save or fill passwords or form data, whatever the switches
say, and the switches cannot be changed there. The toolbar never saves or fills
anything, including the address field. A site keeps at most 20 logins.

On Windows, saved logins are kept by Rust Browser in `logins.json` in the profile's
folder: the sites and usernames as written, and each password encrypted by Windows
(DPAPI) for your user account, so other Windows accounts cannot read them, while
programs running as you can, as with every browser. Deleting the profile deletes
them. WebView2's own password saving is always off. A file that cannot be read (for
example copied from another account) is left as it is and nothing is saved until it
is cleared. Passwords WebView2 saved before cannot be moved over: if you used
"Save and fill passwords" before, Rust Browser says so once; export them from
Microsoft Edge if they were synced there, or save them again when you sign in. On
Linux, logins are kept in your desktop keyring (see
[Linux differences](#linux-differences)).

The form helper that notices sign-ins and fills logins runs in a script world of
its own in the top document of each page: the page's own scripts cannot see it,
call it or read what it fills, and frames inside a page are never filled.

### Importing passwords

Menu (⋮) → Settings → **Import** (also **Import passwords…** in the key button's
panel) takes the passwords CSV file that Chrome, Edge, Brave or Firefox exports; the
section lists the export steps for each. Rust Browser reads only the file you choose,
once, never copies it, and never reads another browser's own files. Cookies are not
imported: sign in once on each site and fill in the imported login.

When it is done, the section says how many logins were added and how many rows were
skipped and why: already saved (your saved login is kept), repeated in the file, not
for an HTTPS site (app logins, plain HTTP), HTTP authentication, a site set to "Never
for this site", more than 20 logins for one site, or empty or not valid (with row
numbers). An import that adds logins turns **Save and fill passwords** on, and the
report has a button to turn it off again. Then delete the exported file: it holds
your passwords in plain text. The file may be at most 10 MiB with at most 50,000
rows; on Windows the window does not respond while the logins are encrypted, which
takes a moment for hundreds of logins and several seconds for a file near that limit.
There the logins are added in one step, all or none; on Linux they go into
the keyring one by one, so if it locks part way the report says how many were added,
and importing the file again adds the rest. Private windows cannot import.

### Seeing and deleting passwords

Menu (⋮) → Settings → **Passwords** lists the site and username of every login saved
in this profile, whether or not saving is on. Search narrows the list by site or
username; it shows at most 200 logins at a time. **Show** shows one password, without
asking you to sign in again, until you hide it, the list changes or you leave Settings.
**Delete** asks first and removes that one login. On Linux a locked keyring is not
unlocked just because you open Settings: the section says it is locked, and **Try
again** asks to unlock it. Private windows show no passwords.

To remove all of them, use **Clear browsing data → Saved passwords** (or **Autofill
data**). Turning a switch off stops saving and filling; what was saved is kept until
you delete or clear it. Rust Browser cannot edit or export saved passwords yet.

## Extensions and ad blocking

Rust Browser comes with an ad blocker, on unless you turn it off with **Block ads
with …, built into Rust Browser** at the top of Menu (⋮) → Settings →
**Extensions**. Turned off (or removed from the list), it stays off until you turn
it back on.

- **Windows: uBlock Origin 1.77.2.** The official release
  (`uBlock0_1.77.2.chromium.zip`, SHA-256
  `636cfa6c640b29ab7251b765225d6c0f580bd9fe830d1319005ea7093cf4303c`, GPL-3.0,
  source at https://github.com/gorhill/uBlock/releases/tag/1.77.2) is built into
  the program unchanged and unpacked into the profile (`built-in\ublock-origin`) on
  first start. It runs in normal and private windows, uses its own filter lists and
  updates them itself, and its panel opens from the shield. Each Rust Browser
  release may bring a newer uBlock Origin. uBlock Origin is a Manifest V2 extension;
  if a future WebView2 stops loading those, it will be replaced.
- **Linux: hBlock's list.** WebKitGTK cannot run extensions, so Rust Browser
  downloads the list of ad, tracking and malware domains that
  [hBlock](https://github.com/hectorm/hblock) publishes
  (https://hblock.molinero.dev/hosts_domains.txt, about 10 MB) and WebKit blocks
  those domains and their subdomains for everything a page loads, in normal and
  private windows. Opening such a site as the page itself still works, so links that
  pass through a tracking domain keep working. A normal window downloads the list on
  first start and again when it is a week old, or with **Update list now**; that
  request is the only one it makes for the blocker. The prepared list takes about
  15 seconds to prepare and about 130 MB in the profile (`content-filters`), and is
  removed when the blocker is turned off. The list is downloaded rather than shipped
  because some of the lists hBlock combines allow only non-commercial use. Blocking
  domains does not remove ads served from a site's own domain, such as video ads on
  YouTube.

Menu (⋮) → Settings → **Extensions** → **Add from folder…** also adds a browser
extension from an unpacked folder you downloaded yourself. Apart from its built-in
ad blocker, Rust Browser never downloads, bundles or updates extensions. The list
shows the extensions, whether each is on, and lets you turn each off or on and
remove it; this lasts after a restart. On Windows, extensions run in normal windows
and, added again each time one opens, in private windows; never in the browser's
own toolbar. Extension pop-ups open from the shield; other extension pages are not
available.

**An extension can read and change every website you open, in normal and private
windows, including what you type.** Add only extensions you trust, from their
official release page.

To use **uBlock Origin Lite** instead of (or beside) the built-in blocker:

1. Open its official releases page, https://github.com/uBlockOrigin/uBOL-home/releases,
   and download the `uBOLite_<version>.chromium.zip` file of the latest release.
2. Check the download: GitHub shows a SHA-256 digest next to each release file. In
   PowerShell, `(Get-FileHash .\uBOLite_<version>.chromium.zip).Hash` must match it.
3. Extract the ZIP into a folder you keep (for example
   `%LOCALAPPDATA%\RustBrowser-extensions\uBOLite`). Do not delete the folder later:
   the extension runs from it.
4. In Rust Browser: Menu (⋮) → Settings → Extensions → Add from folder…,
   and choose the folder that contains `manifest.json`.

uBlock Origin Lite blocks ad and tracker requests by default; it does not hide every
ad box on a page. In the v0.20 tests it blocked every ad and tracker request of a
local test page in three of three runs. The classic uBlock Origin also loads today,
but it uses Manifest V2, which Chromium is retiring, so uBlock Origin Lite is the
one to rely on. On the browser's synthetic benchmark, uBlock Origin Lite added one
background process, about 30 to 40 MiB of private memory and about 20 to 80 ms to
the time until the first page was usable (see VALIDATION.md).

To update an extension, download the new release, extract it to a new folder, remove
the old extension in Rust Browser and add the new folder.

## Website permissions

Camera, microphone, geolocation and notifications can prompt on the active tab after
a user-initiated request. The request opens as a dropdown under the site-information
badge, over the page that asked (which keeps running), and names the requesting site and
what it wants ("meet.example.com wants to use your camera"). Keyboard focus starts on
**Don't allow**, and Allow does nothing for the first half second so the second click
of a double-click on the page cannot allow by accident. Choose Allow or Don't allow, with optional remembering for that exact
scheme, host, port and capability. Only Allow allows: closing the dropdown (Escape,
clicking outside it, opening another dropdown) answers Don't allow for that request
without remembering it. The dropdown counts down the minute before an unanswered
request is denied. Private remembered decisions last only for that window. Unsupported
capabilities, background requests, cross-origin frames and nonsecure origins other
than loopback are denied. Pending requests are denied when their tab navigates,
switches or closes. Windows and WebView2 policies still apply.

Settings → Privacy & security lists remembered rules. Revoking a rule closes tabs to stop
active access and preserves other application rules. The app suppresses WebView2's
automatic persistence for new decisions and resets legacy runtime permission settings
before navigation on startup. A failed or unconfirmed permission clear leaves requests
denied until restart. Keep the Runtime updated if startup security checks fail.

## Clear browsing data

Select categories in **Settings → Clear browsing data**, then confirm. The browser prepares a
blank view and closes every other tab and, from a normal window, the profile's other
normal windows before clearing, so active pages cannot immediately repopulate the old data. Finish or cancel downloads first. Clearing history covers
the active library and engine history; cookies include site storage; cache includes
disk cache and Cache Storage. Engine results are reported only after its callback.

**Saved passwords** and **Autofill data** are separate choices, unchecked by
default. Saved passwords removes Rust Browser's own logins and, on Windows, anything
WebView2 saved before; autofill data uses WebView2's own clearing. Clearing history,
cookies or anything else never removes saved passwords or form data.

Saved session clearing disables URL retention and removes session recovery files.
Closing the tabs also changes the current tab list, even if that category is unchecked.
Bookmarks and downloaded files remain. Library recovery copies are retained because
they can contain otherwise lost bookmarks; they can also contain older history and
permission rules. Review partial failures in the panel. This is logical deletion,
not secure disk erasure. Browsing again can create new data.

See [WebView2 controller options](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2controlleroptions),
[permission persistence](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2permissionrequestedeventargs3),
and [asynchronous browsing data clearing](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2profile2).

## Bookmarks and history

Ctrl+D (or the star) saves the current tab once and opens the star's dropdown to
rename it, move it to a folder or remove it. The bookmark manager (**New bookmark** and **Folders** in the toolbar) supports
adding/editing titles and HTTP(S) URLs, removing bookmarks, nested folders, moving a
bookmark with its folder selector, searching titles/URLs and opening entries in the
current or a new tab. Folder selectors show the full path. Removing a folder asks for
confirmation, then moves its bookmarks to Unfiled and its subfolders up one level. Duplicate bookmark URLs are
not added again. There are limits of 5000 bookmarks and 200 folders; queries show the
first 200 matching results, so narrow the search to find others.

The **bookmarks bar** under the address line (normal windows; Settings > Appearance >
Show bookmarks bar, on by default) shows, in the order they were added:

1. the bookmarks in a top-level folder named Bookmarks bar, Bookmarks Toolbar,
   Favorites bar or Favourites bar (where an import puts another browser's own bar);
2. unfiled bookmarks, including those saved with Ctrl+D;
3. the subfolders of that bar folder, then the other top-level folders.

Click a bookmark to open it in the current tab, or Ctrl+click or middle-click it for a
new tab. A folder opens a dropdown listing its subfolders and bookmarks (up to 200;
the library shows the rest); a subfolder opens in the same dropdown, with its name at
the top to go back.

Right-click a bookmark or folder on the bar or in a folder's dropdown (or press
Shift+F10 on it) for its menu:

- **A bookmark:** Open in new tab, Open in new window, Open in new private window, Edit
  bookmark… (name, address and folder), Delete bookmark, Copy link, Add bookmark… and
  Add folder… (beside it, in the same folder) and Manage bookmarks.
- **A folder:** Open all in tabs (its own bookmarks, not its subfolders'), Rename
  folder…, Delete folder… (asks first; its bookmarks move to Unfiled and its subfolders
  up one level, so no bookmark is deleted), Add bookmark… and Add folder… (inside it)
  and Manage bookmarks.

Add bookmark… starts from the current page's address and title. There is no cut,
paste, separator or sort-by-name, because the bar keeps the order bookmarks were added
in.

Buttons that do not fit in one row are hidden, and **All bookmarks** at
the right shows a `(+N)` count of hidden items and opens the library. The bar is hidden while there is nothing to show, and in
private windows. Bookmarks cannot be dragged onto it or reordered on it.

History records successful top-level navigation completions with titles, URLs and
timestamps, independently of WebView2's native back/forward stack. Repeated completion
events are deduplicated and visits to the same URL within 30 seconds are coalesced.
The latest 10,000 visits are retained. Failed navigation and query-string/credential
URLs are not recorded; fragments are stripped. Consequently search-result and many
sign-in pages are deliberately absent. Page paths and titles can still be sensitive.

Type in the history search field to filter visits as you type; **Filter by date** opens
From/Through dates (it reads "Filter by date: on" while a date is set). Visits are grouped
by day (Today, Yesterday, then the date) and show their local time. Date boundaries use
local calendar days. Search is literal and SQLite's default case folding primarily covers
ASCII. Click an entry's title to open it in the current tab, or use New tab. Individual
removal is available; Clear all history asks for confirmation in the browser's own
dialog, which says what is deleted and what is kept, with Cancel focused.
Clearing this library does not clear WebView2's back stack, cookies, cache or session
URLs. The Record history checkbox pauses/resumes new recording and persists across
restarts. Session restoration remains enabled independently and can retain full query
URLs even when history is paused, unless retention is disabled separately.

`library.sqlite` lives beside `session.json` in the existing profile. SQLite is bundled,
so no separate database installation is needed. One background worker owns the
connection and runs parameterized queries and transactional schema migrations. The
current schema is version 4, including nested bookmark folders and remembered
permission rules. Native browser callbacks never write the database directly. A corrupt
database is preserved as `library.corrupt-<timestamp>` before recovery. A newer schema
or access error disables the library with a notice rather than resetting its data;
ordinary browsing remains available. Back up the profile with the browser closed.
Database files/backups contain personal data, are not encrypted and must stay out of Git.

## Importing bookmarks

Menu (⋮) → Settings → Import → **Import bookmarks…** opens a file dialog. Choose a
bookmarks HTML file exported from another browser:

- Firefox: Bookmarks → Manage bookmarks → Import and Backup → Export Bookmarks to HTML.
- Chrome or Edge: Bookmarks manager (or Favorites) → ⋯ → Export bookmarks.

Rust Browser reads only the file you choose. It never reads another browser's
profile folder or databases. The file is treated as untrusted text: nothing in it
runs, loads from the network or is followed, and only each link's address and the
names of links and folders are read. Only explicit `http://` and `https://`
addresses that bookmarks accept are imported; `javascript:`, `data:`, `file:`,
`place:` and addresses with a user name or password are refused.

Limits: the file may be at most 10 MiB with at most 20,000 links and 32 levels of
folders, or it is refused whole. Titles longer than 256 characters and folder names
longer than 80 are shortened; addresses longer than 8,192 characters are refused.

Each bookmark keeps its complete folder path, and an existing folder with the same
path is reused. The exporting browser's own bookmarks bar (marked in the file) keeps
its name when the bookmarks bar recognises it, and is otherwise imported as
"Bookmarks bar", so a translated name still shows on the bar. Nested folders remain inside their parent folders. The summary reports
how many nested folders were in the export.
Addresses you already have, or that repeat in the file, are skipped. When the import
finishes, a notice says how many were added, skipped as duplicates and refused, and
why. The import is all or nothing: if it fails, the file is refused, or it would
pass the 5,000 bookmark limit, your bookmarks stay as they were. Private windows
cannot import.

## Downloads

When WebView2 starts an HTTP(S) file download, choose its destination **folder** in the
Windows picker. The browser sanitizes the server-suggested filename, rejects path
traversal/device names/alternate data streams, and stages the file in an app-created
subfolder of that destination. Completed files move atomically without replacing an
existing file: collisions receive `(1)`, `(2)`, and so on. The actual final name appears
in the manager. Windows file metadata, including any runtime-written zone information,
is retained by the same-volume move. No downloaded file is automatically opened or
executed. Open folder opens the selected directory in Explorer only.

The manager displays received/total bytes when available, completion, failures and
cancellation. Cancel uses WebView2's native API; cancelled/interrupted partial files
are cleaned up when safe. No progress for two minutes cancels a stalled transfer.
Interrupted operations are not resumed automatically by the application. Native retry
behavior can briefly precede an interruption event. Duplicate simultaneous downloads
from one address are rejected, with at most 16 active transfers and 256 in-memory
records. Download records are session-only; pause/resume and restart resumption are
not implemented. Unknown content lengths show bytes without a percentage. Blob/data
downloads are unsupported. Destination errors, runtime security policy and network
errors can fail a download; no certificate or security check is bypassed.

Abrupt browser termination can leave a `.rust-browser-download-*` staging directory.
Finalization failures preserve the staged file instead of overwriting another file.
New staging directories carry a locked ownership lease. Selecting a destination
checks up to 256 immediate entries off the UI thread and removes only recognized,
unlocked, empty abandoned staging directories. Live transfers, reparse points,
legacy/unrecognized directories and every directory containing a payload are kept.
Review nonempty staging folders manually: their files may be incomplete or complete.
No disk-wide/startup scan or automatic deletion of potentially completed files occurs.
Do not manually remove staging directories while transfers are active. Prefer a download
folder outside the source checkout. Downloaded content remains untrusted.

The Windows adapter uses native `DownloadStarting` deferrals, `StateChanged`, progress
queries and `Cancel`. Wry's high-level callbacks alone do not expose the required
progress/cancellation controls. See [download operations](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2downloadoperation)
and [destination behavior](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2downloadstartingeventargs).

## Structure and next steps

```text
src/main.rs           Entry point; picks the Windows or Linux front end
src/app.rs            Event loop, session lifetime, layout, profile and state
src/navigation.rs     URL normalization and scheme policy, with unit tests
src/tabs.rs           Engine-independent tab IDs, ordering and selection
src/background.rs     Engine-independent sleeping eligibility and callback generations
src/native_background.rs Optional WebView2 suspend/resume/audio adapter
src/native_activity.rs Native activity classification, fullscreen and process failures
src/native_menu.rs    The own engine's item in WebView2's right-click menu
src/native_popup.rs   Bounded UI-thread popup deferrals and linked native views
src/settings.rs       Search provider settings and query encoding
src/storage.rs        Validated snapshots, profile lock and background persistence
src/privacy.rs        Private profile leases and clearing/retention policy
src/security.rs       Exact-origin permission types and connection indicators
src/native_security.rs Windows permission deferrals and confirmed engine data clearing
src/library.rs        SQLite bookmark/folder/history model and migrations
src/library_worker.rs Bounded database worker and application replies
src/downloads.rs      Filename policy, stall tracking and no-overwrite finalization
src/download_recovery.rs Locked staging ownership and bounded empty-folder recovery
src/native_downloads.rs Windows picker and WebView2 download operations
src/lib.rs            Testable core shared by application and integration tests
src/engine.rs         Wry content view and Windows COM adapter
src/engine_api.rs     Validated engine-independent navigation and owned page events
src/ui/mod.rs         Toolbar commands and serializable view state
src/ui/toolbar.html   Local accessible toolbar
```

The Linux front end is `src/linux.rs` with the other `src/linux_*.rs` files
(WebKitGTK downloads, permissions, forms and keyring, shield, built-in blocker,
hand-off, picker and default browser); the toolbar page, library, settings and
session code are shared. [ARCHITECTURE.md](https://github.com/Niithursan/RustBrowser/blob/main/ARCHITECTURE.md) has the details.

Each tab owns one engine instance with its own navigation state. All content tabs
share the site's WebView2 context, while the toolbar remains separate. Native events
carry stable tab IDs, including background callbacks; late events from closed tabs
are ignored. Switching hides/shows views without recreation. The generic tab model,
settings, library model and persistence do not depend on WebView2. Native download
operations stay in the Windows adapter; UI rendering uses plain serializable records.
Each profile runs in its own process (see [Profiles](#profiles)). Add an engine
trait only when a second backend's actual requirements are known. Servo would need
its own embedding, rendering/input integration and compatibility testing; it cannot
simply be substituted into Wry. No Servo dependency is included.

## Local diagnostics

**Settings → System → Diagnostics** shows fixed application
event categories, timestamps and counts. Refresh reads the current bounded
snapshot; Clear requires confirmation and removes only diagnostic records.
Bookmarks, history, cookies, sessions and downloaded files remain. New events
may be recorded after clearing. Nothing is uploaded automatically.

Normal profiles store `local-diagnostics/journal.json` (at most 128 entries and
32 KiB), a bounded temporary file, a lock and a run marker. Writes are coalesced
off the UI thread. No URL, page title, form data, cookie, password, token, file
path or arbitrary error payload is accepted by this diagnostic API. Private
windows do not open the journal or its worker. Local times/counts can still reveal
application usage; protect the profile with your Windows account permissions.
Unreadable or unsupported records are preserved until explicitly cleared.

A leftover run marker produces a recovery notice on the next normal startup.
It is a best-effort unclean-exit hint, not a crash dump or proof that every
storage flush succeeded. Unsaved page state is not recovered. Release panic
feedback omits payloads and paths; debug startup failures use a static console
message. There is no remote crash-reporting service.

See [production architecture](https://github.com/Niithursan/RustBrowser/blob/main/ARCHITECTURE.md), [acceptance results](https://github.com/Niithursan/RustBrowser/blob/main/validation/DAILY_DRIVER.md)
and [v0.11 measurements](https://github.com/Niithursan/RustBrowser/blob/main/benchmarks/V011_RESULTS.md) for the verified scope.

## Development checks

```powershell
rustup component add rustfmt clippy
cargo fmt --all -- --check
cargo test --locked --all-targets --all-features
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo build --locked
cargo build --locked --release
```

See [VALIDATION.md](VALIDATION.md) for checks actually performed and known gaps.
GitHub Actions runs formatting, Clippy with warnings treated as errors, all regular
and native WebView2 tests, and a parallel optimized Windows build on pull requests and
`main` (open a draft pull request to get CI for a feature branch). Dependency security
runs `cargo audit --deny warnings` on main, daily, and on pull requests that change
dependencies, and once a day also examines the newest published version. `cargo vet` checks
that every library in the own engine's programs has a published review or a record in
[docs/library-records.md](https://github.com/Niithursan/RustBrowser/blob/main/docs/library-records.md). Caching and
measured timings: [CI.md](https://github.com/Niithursan/RustBrowser/blob/main/CI.md). Dependabot proposes Cargo and Actions updates.

### The own engine (in development)

`engine/` holds the own engine, a web engine written from scratch in Rust (see
`docs/adr/0003-build-our-own-web-engine.md`). It is a separate package that the
browser uses only for its own test pages (below). So far
it reads HTML into a node tree by the standard's rules, lays out blocks and lines of
text and draws them on the CPU with the shipped Liberation fonts (Serif, Sans and
Mono, each in regular, italic, bold and bold italic; SIL Open Font License,
`engine/fonts/`). The HTML tokenizer (`engine/src/html/tokenizer.rs`)
passes the html5lib tokenizer tests (`engine/tests/html5lib/`), and the tree builder
(`engine/src/html/tree_builder.rs`) passes the tree construction tests from
web-platform-tests (`engine/tests/wpt-tree/`). The CSS reader (`engine/src/css/`)
passes the CSS syntax and supported colour cases of css-parsing-tests
(`engine/tests/css-parsing/`). Pages and style sheets can be in any of the web's standard
encodings (`engine/src/encoding.rs`, on the `encoding_rs` library; html5lib's encoding tests
are in `engine/tests/html5lib/`) and packed with gzip, up to 16 MiB for a page. Links, style sheets, `@import` and pictures resolve their
addresses by the URL standard, `<base>` included (`web-address/`, on the `url` library;
its record is in `docs/library-records.md`), and pass its public tests
(`web-address/tests/wpt-url/`). Each README lists the exceptions. In
development builds on Windows it fetches pages with their style sheets and pictures from real
servers: the browser holds the rules for what is asked for and accepted
(`request-rules/`), and the library that connects (`fetching/`) runs in a process of its
own; see `SECURITY.md`. Pages are styled
by the cascade: the browser's default style sheet (`engine/src/style/default.css`,
from the HTML standard's rendering section), the page's `<style>` and
`<link rel=stylesheet>` sheets with `@import`, `@media` and `@supports`, and `style`
attributes, with `!important`, `inherit`, `initial` and
`unset`. Selectors: type, class, ID, attribute, the four combinators, `:root`,
`:empty`, `:link`, `:not()`, the `:first-child` and `:nth-child()` family, `:checked`,
`:disabled` and `:enabled` as the HTML says,
`::before` and `::after`. `:hover`, `:focus` (with `:focus-visible` and `:focus-within`),
`:active`, `:visited` and `:target` are valid and never match, so other selectors in the
same rule count. `@media` knows sizes, shape and resolution of the page area, in the old
and the range form, `not`, `and` and `or`, and what never changes here:
light colours, a mouse, no scripts and no wish for less motion. The page area stands for
the whole screen, so `device-width` is its width. `@supports` asks the readers that the
page's own rules go through, so its answers are what the engine does. A page whose styles
depend on the page area is styled again when it is resized or zoomed; if that takes longer
than 0.1 seconds, it shows its old styles at the new size until the new ones are there, and
it may load pictures that only the new size needs. Conditions go at most 32 levels into each
other. Rules inside other rules, `@layer` and `@container` are ignored. Properties so far: `display` (`block`, `flow-root`,
`list-item`, `inline`, `inline-block`, `flex`, `inline-flex`, `grid`, `inline-grid`,
`none`, and the values for tables and their parts), tables (`table-layout`, `border-collapse`, `border-spacing`,
`caption-side`, `empty-cells`, `vertical-align`, `colspan`, `rowspan` and `span`), flexbox
(`flex` and `flex-flow` with their parts, `order`, `gap`, `justify-content`, `align-items`,
`align-self`, `align-content`, `place-content`, `place-items`, `place-self` and the old
`-webkit-` names), grid (`grid` and `grid-template` with their parts, `grid-auto-rows`,
`grid-auto-columns`, `grid-auto-flow`, `grid-area` with its parts, `justify-items` and
`justify-self`, which also moves blocks outside a grid), columns (`columns` with its parts,
`column-gap`, `column-fill`, `column-rule` with its parts, `break-before`, `break-after` and
`break-inside` with their old `page-break-` and `-webkit-column-break-` names, `orphans` and
`widows`, but not `column-span`), `color` (also by the names of system colours, such as
`ButtonText`, with the same values on every computer), text (`font` and its family, size, weight,
style and line height, `text-align` with `justify` and the `-webkit-` values that also move blocks, `text-indent`, `letter-spacing`,
`word-spacing`, `text-transform`, `text-decoration` with its line and colour,
`white-space` (with `break-spaces`), `word-break`, `overflow-wrap`, `vertical-align`), the box model (`width`,
`height`, their minimums and maximums, margins, padding, borders in every style,
`border-radius`, `box-sizing`), all of these also by their logical names (such as
`margin-inline-start`, `block-size` or `inset`), `position` with its offsets and `z-index`
(a `sticky` box stays in its place and never sticks), `float`,
`clear`, `overflow` with `overflow-x`, `overflow-y` and their logical names (on the root
element or the body every value, which goes to the page area; other boxes scroll on their
own with `auto` and `scroll` and cut with `hidden`, each direction by itself, but `clip` in
one direction beside `visible` in the other cuts nothing), `transform` where it only moves
(`translate` and its like; with anything else in it, it is ignored), `-webkit-line-clamp`
in a vertical `-webkit-box` (without the ellipsis), `opacity`, `visibility`,
`background` (its colour, and one picture with `background-repeat`,
`background-position` and `background-attachment`), `list-style` (the types of CSS 2,
but no pictures), and generated text (`content` with strings, `counter()`, `counters()`, `attr()` and quote
marks, `counter-reset`, `counter-increment`, `quotes`); anything else is ignored
as if never written and named in the page's list of what it ignored
(`Page::ignored`). Lengths take `px`, `em`, `rem`, `%`, `ex`, `ch`, the print
units and those of the page area (`vw`, `vh`, `vi`, `vb`, `vmin` and `vmax`, with `s`, `l` or
`d` before them, which all mean the same here). `calc()`, `min()`, `max()` and `clamp()` work wherever one of these properties
takes a length, a percentage or a number, with units mixed; other functions, such as
`sin()`, make a declaration invalid. Functions go at most 32 levels into each other, and
one that still has more than 256 sums in it once it is worked out as far as possible is
invalid. Variables (`--name` and `var()`) work in every property, shorthands included,
with fallbacks. A value may become at most 64 KiB long once its variables are filled in,
and all values of a page together 32 MiB; a declaration past that counts as if its variable
were missing. The steps that takes are limited too (about 32 million a page), and so are the
variables in the elements around one (about a million) and the memory of the lists read
from such values (64 MiB): what goes past them is ignored. The sizes of a page that mix
percentages with lengths take at most 64 MiB, and one past that is `auto`.
Block boxes follow the CSS 2 box model, vertical margins collapse where
CSS 2 says they do, and border widths snap to whole screen pixels. Logical names stand for
the sides of text that runs from left to right, whatever a page's `direction` says. Round
corners cut backgrounds, borders in every style and, with `overflow: hidden`, what is in the
box; clicks go by them too. In a nest of more than 16 such boxes, only the innermost 16 cut
to their round shape and the others to their rectangle. Flexbox follows
the standard, and Edge where the standard leaves something open; `visibility: collapse`
only hides an item, and `safe` counts only across the row for a box out of the flow.
Grids follow both in the same way: tracks of every kind with `minmax()`, `fit-content()`
and `repeat()`, `auto-fill` and `auto-fit` included, lines and areas with names, placement
with and without `dense`, and boxes out of the flow in the area they name. A grid has at
most 10,000 rows and as many columns, and what goes past them is in the last one. The work of
finding room for the items of one grid is limited: past that, which takes many hundreds of
items of different sizes, they go side by side below the rest. `subgrid`
and masonry are ignored, `justify-self: baseline` counts as `start`, and a tick box stays
square where Edge stretches its box.
Pages in quirks mode (without a doctype, or with an old one) follow Edge as a whole too:
percentage heights look past boxes without a height, the page fills its window, and lines
are only as tall as what is on them, the last also in limited quirks mode.
Columns follow Edge: they are as low as their contents allow, or filled one after the other
with `column-fill: auto` in a box of a set height, and lines, list items and blocks go on in
the next one. A divided box shows its upper edge in its first column and its lower edge in its
last. Tables, floats, flex containers, grids, boxes that scroll and boxes with columns of their
own stay whole, where Edge divides some of them. All boxes of a page together have at most
100,000 columns, and divided boxes at most 200,000 parts, in equal shares but at least two for each.
Tables follow the standard and Edge too: parts that the page leaves out are
made up, a column that is not shown (`visibility: collapse`) takes no room, and pages in
quirks mode get the cell heights and margins that Edge gives them. A cell spans at most
1,000 columns and 65,534 rows. The cells of one page share borders in at most about a
million places (a table of ordinary cells takes two for each cell); the borders of a table
past that stand beside each other. Where countless cells span countless rows, a cell makes
only its last row taller. Attributes from before style
sheets count as the HTML standard's rendering section says, and every rule of the page
wins over them: `width`, `height`, `align`, `valign`, `bgcolor`, `background`, `border`,
`bordercolor`, `cellpadding`, `cellspacing`, `frame`, `rules`, `nowrap`, `hspace`,
`vspace`, `frameborder`, `clear`, `size`, `noshade`, and those of `<font>` and `<body>`
(but not `vlink` and `alink`, as no link counts as visited or pressed). Those of
`<marquee>`, which stands still, do nothing. `<center>`
and `align` also move the blocks and tables in an element, as in other browsers. Lines go around
floats, and everything is painted in the order of CSS 2 appendix E. Shapes are cut to
what shows before they are filled. `<img>` and background pictures are PNG and JPEG files
of every colour type, progressive and interlaced ones too, and the first frame of GIF
files. They are turned as the camera noted in them (Exif); text and colour profiles inside
the files are not read. Pictures may also be written into the page as `data:` addresses,
which work for nothing else. The browser hands over a picture's bytes and only the page
process decodes them. One that is missing or damaged, or that makes the decoder fail, shows
as missing like in Edge: an icon with its `alt` text, or a frame of its size. One that is too
large or of a kind that is not supported, such as SVG, WebP and AVIF, keeps its space
without a frame, and shows its `alt` text there if it has any. The kind is known by how the
address ends, so a WebP file whose address does not end in `.webp` shows as missing. List items are numbered by the counter `list-item`,
with HTML's `start`, `reversed`, `value` and `type`; quote marks are English ones unless
the page sets others, whatever its language. Text is split into
runs by node, font and script, shaped by `harfrust` (kerning and ligatures included)
and broken into lines where `icu_segmenter` allows it, and inside words as `word-break` and
`overflow-wrap` say; there is no hyphenation except at soft hyphens. A character the fonts do not have shows as an empty box (Armenian and
Georgian numbers do), and right-to-left text is drawn from left to right. The letter shapes a page has drawn are
kept in at most 8 MiB. The test pages that ship
with the browser are in `engine/pages/`: Start (`start.html`) lists the others, Rules
(`rules.html`) shows each selector and cascade rule as a green line, Boxes
(`boxes.html`) shows sizes, margins, margin collapsing, borders, padding, units,
colours, round corners and logical names, Article (`article.html`) shows text: lines, alignment, styles, spacing,
white space, long words and inline blocks, Magazine (`magazine.html`) shows floats, positioned
and overlapping boxes, opacity and a header that stays in place, Flexbox (`flexbox.html`) shows rows and
columns that share their room, wrap and line up, Grid (`grid.html`) shows rows and columns
that share their sizes, with names, spans and alignment, Tables (`tables.html`) shows column widths,
cells over several rows and columns, captions and shared borders, Columns (`columns.html`) shows text and boxes
divided between columns, Scrolling boxes
(`scrolling.html`) shows boxes that scroll on their own, in each other and sideways too, Discussion
(`discussion.html`) shows replies in nested tables, laid out by old attributes, Lists
(`lists.html`) shows nested lists, numbers and bullets, counters, quotes and text that
only the style sheet adds, Sections (`sections.html`) shows a contents list, footnotes and other links to
a part of the same page, Pictures (`pictures.html`) shows PNG, JPEG and GIF
pictures and backgrounds with their sizes, transparency, repeating and positions, and
missing ones,
Forms (`forms.html`) shows form controls, `<details>`, embedded pages and what is there
for browsers without scripts,
Broken (`broken.html`) has damaged HTML and style sheets, features the engine does not
have, characters its fonts do not have and right-to-left text, and Long (`long.html`)
has about 10,000 elements, 15,000 words and 50 pictures, with one screen full of small
text. `engine/tests/ignored.txt` names what each of them had ignored.
Pages run no scripts: what `<noscript>` holds shows, in the head as well as the body, and
`<details>` is always open. Form controls are plain boxes at about Edge's size with their
label, value or chosen option, and do nothing; a password shows as dots, hidden fields do
not show, and a range or colour field is an empty box. A page in an `<iframe>`,
`<object>` or `<embed>` is never loaded: its box stays in its place and holds a link to
it, "Embedded page:" with its title or address (only the words when it is written into the
page itself). An `<object>` that is not a page shows
what stands in for it, as `<audio>` does. A `<video>` has a box of the size it has in Edge,
with what stands in for it inside. `<picture>` shows the first `<source>` whose `media` and
`type` suit, chosen again when the page area changes; pictures for denser screens (`2x`, `100w`)
are not looked at.
Elements with a drawing of their own, such as `<progress>`, show only what is in them,
SVG, MathML and templates are read but not drawn yet, and each such element on a page is
named in the same list. Elements nest at most
512 levels. A page stops loading at 2 million nodes, or earlier when its boxes, styles and text
would take more than about 850 MiB, and a picture stops at 1 million drawing steps: in
both cases the page shows what it has, and the browser's notice bar says so until the tab
moves to another page (see "Notices about a page" below). Attributes count toward the
nodes, style rules take at most about 300 MiB, a rule with more than 100,000 selectors is
left out with the same notice, and a page shows at most its first 500,000 lines of text. Past 256 MiB of copies for
nested `opacity`, each thing fades on its own instead of as a group. Style sheets add
at most 1 MiB of text to a page with `content`, and a `counter-reset` or
`counter-increment` with more than 100 counters is ignored. A picture has at most 16,384
pixels on a side and 64 megapixels, and one is only decoded if the memory for that fits beside
the page's text; a page uses at most 1,024 style sheets and
shows at most its first 2,304 pictures.

Only the pictures near the screen are decoded: those up to one screen away, before they are
seen, and they are dropped when they are more than two screens away. Of those past the edge
of the screen only the pixels at the size they show at are kept. The files stay in
memory, so they come back when the page scrolls to them again. A picture that shows at half
its size or smaller is kept at the smallest halving that is still as large as it shows, and
decoded again when zooming or resizing needs more. All decoded pictures of a page and their
copies at the exact size take at most 256 MiB together, the copies at most 64 MiB of it; one on the screen that does not fit
leaves its space empty. After a jump to large pictures the page shows first and they follow.

A page arrives in pieces of any size and always ends the same as when it is loaded at once
(`Page::open`, `add`, `end`, `work`). The engine asks for each style sheet and picture
through its events and is told what came of it, says when the page can be shown for the
first time, when it changed and when it is complete, and does its work in short pieces.

A page shows before all of it is there: once there is some text and every style sheet named
in its `<head>`, with those they import, has arrived or failed, at most 3 seconds after the
site's answer. Style sheets named further down and pictures never hold it back; one without
text shows with its first picture. A picture whose size the page states keeps its space from
the start, any other takes none until it arrives, and what stands for a missing picture shows
only once it failed. What arrives is shown together, at most about 4 times a second and in
about half of the page process's time, and the finished page at once. While a page waits for
files, what stands without them shows after 30 ms. A page of more than 768 KiB shows its
start first, before the rest of it is read. Large pictures below the first ones are tried
for damage only once the page is complete, so one that turns out to be damaged is replaced a
moment later. The text at the top of
the window stays in place meanwhile, Back and Reload return to where the page was once it is
that long, a `#section` is jumped to when it arrives, and none of this moves the page any more
once a person scrolls. The measuring test loads a page of 2 MB while it scrolls all the time
and reports the longest wait, which should be at most 100 ms. A few things are still done in one go and can take
longer: one paragraph or style rule of megabytes, one large picture, sharing out the room
in one flex container, grid or table of very many items, the list of up to
1 million drawing steps, and each walk over all of a large page.

Ways between the engines, all in a new tab in front, while the tab they start from stays as it
is (no tab ever changes its engine, and nothing moves by itself): with the own engine turned
on, right-click a website for **Open link in own engine** or **Open page in own engine**, or its
tab for **Open in own engine**. An own-engine tab says **Own engine** beside the connection lock;
click either for the site panel, which has the usual connection words, says that scripts are off
and no cookies are kept, and offers **Open in system engine**, as the tab's menu does. Test pages
and refusal pages for a bad certificate do not offer it, and private windows have no way in.

Own-engine tabs (Windows, development builds only): Settings > System >
**Own engine (experimental)**, off by default, adds **New own engine tab** to the
Menu's New group in normal windows. It opens a tab, its address field ready for typing,
in which the own engine draws the
Start test page in a locked-down page process (`rust-browser-page.exe`, beside
`rust-browser.exe`), which runs in a Windows container of its own that is deleted
before the process runs. An address typed there, or chosen from the suggestions, opens
the website over `https`, without scripts and cookies. Many pages will look wrong or stay
empty without their scripts. A website that the own engine does not open, for example because
of its certificate, a proxy set in Windows or a Windows before 11, shows a refusal page with
the reason and, where that is safe, **Open in system engine**, which opens it in a new tab.
Anything that is not a website's address or words, such as `file:`, is an error as in
other tabs. A website's address with a username or password in it is refused for that, and is shown and
opened without them. If it is unclear where the password ends, because of a `/` or `?` in
it or another `@` further on, a notice refuses it instead of a page. An address that is over 8,192 bytes long is refused without a button,
because the system engine does not open it either. Typed words show a refusal page with **Search in system engine**. A refusal page
has its place in the tab's Back list, and Reload checks the address again. A test
page's address, such as `rust-browser:test/boxes`, opens that page. Bookmarks, history
entries and Home open a new tab with the system engine. The page scrolls with the wheel, the arrow keys, Page Up, Page Down, Space,
Shift+Space, Home and End once it has the keyboard (click it or select its tab); the
browser's shortcuts still come first. A page that is higher or wider than its area has a
scrollbar for that, as wide as Edge's at every display scale and zoom, in one plain style
that pages cannot change. Drag its thumb, also with the pointer outside the page, or press
beside the thumb and hold to go on a screen at a time. Sideways a page also scrolls with
Shift and the wheel, a wheel that turns sideways, and the Left and Right keys. Boxes inside
a page that scroll on their own (`overflow: auto` and `scroll`) have the same bars. The wheel
scrolls the innermost box under the pointer that can still go that way, then the box around
it and at last the page. Marking text past the edge of a box scrolls it too, and a page
opened at a `#section` scrolls the boxes around that section. The keys scroll only the page,
so such boxes cannot be scrolled with the keyboard yet, and Back returns to the page's
position but not to that of its boxes. Resizing lays the page out again and keeps its scroll position. Zoom works as in website tabs, in the
same steps from 25% to 500%, with the keys, Ctrl with the wheel and the Menu. The text at
the top of the window stays in place, and the zoom belongs to the tab: it stays through
links, Back and Reload, and is 100% again after a restart.
Text can be marked as in Edge: drag over it, double-click a word, triple-click a
paragraph, reach further with Shift and a click, or mark everything with Ctrl+A. Dragging
past an edge scrolls and goes on marking, and a drag that starts on a link
marks its text instead of following it. The colour behind marked text is light blue, or grey while the page
does not have the keyboard, darker on a dark page, and pages cannot choose it; it stays marked when the
page is scrolled, resized or zoomed and when another tab is shown, until you click other
text, an empty place, a form field or a link, or another page opens. Ctrl+C or Ctrl+Insert copies
it as plain text, as does **Copy** in the menu of a right-click on it. The text is as Edge copies it, but for a line
break more or less at the start or end of a few pages: cells of a table are
separated by tabs, `pre` keeps its spaces, capitals are as the page wrote them, and descriptions of pictures and what
is in form fields come along. Unlike in Edge, soft hyphens are left out and non-breaking spaces become ordinary ones. If the page
does not answer within 2 seconds or the text is over 8 MB, a notice says that nothing was copied. Text cannot be marked with the
arrow keys yet.

Ctrl+F, the Menu and **Find in page** in the menu of a right-click on the page open a find bar at the
top right of the page, with the marked text if that is one short line, or else what was last looked for in that
tab. Matches are yellow and the current one orange, and the bar says which of how many it is. The search ignores
capitals and accents ("cafe" finds "café", "strasse" finds "straße"), goes on over the ends of lines but not of
paragraphs, and finds what Edge finds; text that a page keeps from being marked is found and
coloured too. Enter and F3 go to the next match, with Shift to the one before, round and round. More than 1,000
matches are not counted ("1,000+") or coloured, but Next still reaches them. While a page loads, the bar
searches what has arrived and says "Searching…" as long as that has no match; when part of the page is missing, the
count says "in the part shown". The bar stays open while you scroll, click, zoom or look at another tab. Escape, its × or another
page close it, and the current match is then marked. The words are kept in memory only, for that tab.

Printing is not
available yet; Ctrl+P says so and offers **Open in system engine** for a website (on a stopped or refusal page, find, zoom and print all require a website page). An own-engine tab never sleeps: hidden, it keeps its page process and gives up
the memory of its picture and of the decoded pictures on its page, which come back when the tab is shown. A click
on a link opens that test page in the same tab, with its address and title, and Back and Forward return to where each page was scrolled to. A link to a
website is treated like a typed address, refusal pages included. A link to
anything else, such as a mail address (`mailto:`), `javascript:`, `data:` or from a website one
of the browser's own pages, opens nowhere, and a notice says so. A link to a part of
the same page (`#part`, an `id` or an old `<a name>`) goes there without loading the page again,
as in Edge, and Back returns to where the page was left; `#` and `#top` lead to the top, and a
part that the page does not have leaves it where it is. Unlike in Edge, an empty `<a name>` before a
heading leads to the heading itself and not to the space above it, `scroll-margin` and
`scroll-padding` are ignored, and the keyboard does not follow to the part. Until everything has arrived the tab shows
that it is loading. The page before stays in view until the new one has something to show;
once the new one has answered, the address field shows its address and the page before takes
no more input. Stop shows what has arrived, or stays on the page before if no text has, or if the page still
shows nothing 5 seconds later. Ctrl and a click, or a middle-click, opens a link in a new own-engine tab behind the page,
and a link that asks for a new window opens one in front. Right-click a link for **Open link
in new tab** (behind the page), **Open link in system engine** and **Copy link address**, and
anywhere else, or press Shift+F10 or the Menu key, for **Back**, **Forward**, **Reload**, **Select all** and **Open
page in system engine**. Test pages open only in the own engine, so their menus leave out the
system engine. Links cannot be reached with the keyboard yet, and the list of pages is not
saved with the session. A tab keeps its engine for its whole life, and Duplicate tab, Reopen closed tab and Reopen
closed window keep it too. Own-engine tabs are saved with the
session, website addresses included, and come back while the switch is on; turned off, they
are left out at the next start (a version that does not know such a tab opens a new-tab page
in its place). A tab that comes back goes through every check again, so it may show a refusal
page. Typed words, and an address that had a username or password in it or is too long, are
not saved: such a tab comes back as the Start page. Websites that have
shown are in the browser history under the same rules as in other tabs (addresses with a query
and a site's error pages are left out), and refusal pages are not. Apart from the history and
the session the own engine keeps nothing of a website on disk, and Clear browsing data
covers both.
Notices about a page: when part of it is missing, the toolbar says so in one notice, the first
of these that applies. The page is too large and only its beginning shows; it has more files
than the own engine loads; the connection broke off, so the page is incomplete; the site
refused the request (401, 403, 406 or 429) and its own page about that shows; or a style sheet
named at its top is missing. A button beside it does what can help: **Try again** loads the
page again, and **Open in system engine** (websites only) opens it in a new tab. A missing
picture gives no notice, and neither does what is missing because you pressed Stop. A page
that broke off before anything readable had arrived shows a refusal page.
A page that wants to forward you by itself, with `<meta http-equiv="refresh">` or a `Refresh`
header, stays where it is, however long it would wait. Of the notices about the page the
first says where to, by the host or within the same site by the address, and **Go to** opens
that as a link on the page would. Dismissing it leaves you on the page. There is no button for
an address that a link could not open either, such as `mailto:`, and no notice for a page that
only loads itself again, which it does not do either. Redirects by the server's answer (such as 301 and 302) are followed as before.
When its page process does not answer for 5 seconds (it is asked once a second), or takes
longer than that for a picture once its page is ready to be shown, the
picture is dimmed and the toolbar asks "This page isn't responding" with **Wait**
(another 5 seconds), **Close page** and, for a website, **Open in system engine**. The browser reads the memory of every page
process about every 10 ms, on a thread of its own, and ends one that uses more than
1 GiB, shared memory included. When Windows reports that the computer is running low on
memory, it ends the page process that uses the most, those of hidden tabs before those of
shown ones, and after a second the next one if memory is still low.
When its page process crashes, sends something a correct page process never sends,
cannot be locked down, uses more than 1 GiB, is ended because the computer runs low on
memory, is closed after it stopped responding, or
the engine stops the page because its structure broke, the
tab shows a stopped page in the browser's own toolbar page (nothing on it comes from the
page) with one sentence for the cause and a **Try again** button, and writes only a code to the local diagnostics
record (`page_process_crashed`, `page_process_bad_message`, `page_structure_broken`,
`page_lockdown_failed`, `page_process_over_memory`, `page_process_low_memory`,
`page_process_hung`). Each refusal page is counted there too, as a code for its reason
without the address (such as `refused_gate_shut` or `refused_login`). Try again does what Reload does: it starts the page again in a new,
fully locked-down page process; nothing restarts by itself or falls back to the system
engine. The page program and the Liberation fonts'
licence (`LICENSE-LIBERATION-FONTS.txt`) ship in the ZIP and Setup; public releases
are built with `RUST_BROWSER_PUBLIC_RELEASE` set to the time of the build (seconds since
1970, UTC), which removes the switch. A public build that had it would open
websites in the own engine for 60 days after that time, by the PC's clock, because nothing updates
Rust Browser by itself: during the last 14 days a notice on websites would say so, and after them,
or while the clock is set to before the build, a refusal page would, with **Open in system
engine**. Builds from source have no such end. Websites also stay closed in the own engine while
Windows is set to use a proxy or a proxy script (**Automatically detect settings** alone does
not count), and each reason why one does not open has a refusal page of its own: the site has
no secure connection, a certificate that is not valid (that page offers only **Try again**),
no answer, a file instead of a page, and so on. In every build websites need Windows 11
or later, where the lockdown was tested against attacks. Test pages and everything else are
not affected. From source, build the page program and, for websites, the
network program next to the browser first:

```powershell
cargo build -p rust-browser-page
cargo build -p rust-browser-network
cargo run
```

Its own checks, which CI runs on Windows and Linux when `engine/`, `web-address/`,
`request-rules/`, `fetching/` or `network/` changes:

```powershell
cargo fmt -p own-engine -p own-engine-layout-tests -p own-engine-saved-pages -p web-address -p request-rules -p fetching -p rust-browser-network -- --check
cargo clippy -p own-engine -p own-engine-layout-tests -p own-engine-saved-pages -p web-address -p request-rules -p fetching -p rust-browser-network --locked --all-targets -- -D warnings
cargo test -p own-engine -p own-engine-layout-tests -p own-engine-saved-pages -p web-address -p request-rules -p fetching -p rust-browser-network --locked
cargo clippy -p fetching --features test-server --locked --all-targets -- -D warnings
cargo test -p fetching --features test-server --locked
cargo clippy -p own-engine-saved-pages --no-default-features --locked --all-targets -- -D warnings
cargo clippy -p rust-browser-network --features test-server --locked --all-targets -- -D warnings
cargo test -p rust-browser-network --features test-server --test loop --test certificates --test test_server --locked
cargo test -p fetching --release --locked
cargo run --release -p own-engine-layout-tests -- --fetch
```

The commands with `test-server` build `fetching/` once more, with a way to a test
server that the tests start on this computer. Builds for people cannot contain it, which the
command after them shows, and the tests contact no other server. (Windows itself may ask
Microsoft about an issuer of certificates it does not know, which a few tests show it.)

`fetching/` runs in the network program (`network/`, `rust-browser-network.exe`), which the
browser starts locked down for the first real site in an own-engine tab. It is packaged
already, but public releases have no own-engine tabs to start it. On Windows its tests start it for real. In the
browser itself eight tests do, which open pages from the test server in a window. The first
of these three follows links within a site and to another, goes back and forward and reloads;
the second opens links in new tabs and goes through the menus of a link and of a page; the
third goes through refusal pages with each set of buttons:

```powershell
cargo build -p rust-browser-page
cargo build -p rust-browser-network --features test-server
cargo test --bin rust-browser native_own_engine_follows_links_across_sites -- --ignored
cargo test --bin rust-browser native_own_engine_opens_links_beside_and_has_menus -- --ignored
cargo test --bin rust-browser native_own_engine_ways_in_and_out -- --ignored
cargo test --bin rust-browser native_private_windows_have_no_way_into_the_own_engine -- --ignored
cargo test --bin rust-browser native_own_engine_says_why_a_website_does_not_open -- --ignored
```

One more, which visits
servers with withdrawn certificates and runs every night, has to be asked for:

```powershell
cargo test -p rust-browser-network --test certificates -- --ignored --nocapture
```

The picture tests compare exact pixels with the stored pictures in
`engine/tests/pictures/`. After an intended change, rewrite them with
`UPDATE_PICTURES=1 cargo test -p own-engine --test pictures` (which also rewrites
`engine/tests/ignored.txt`) and list the changed
pictures in the pull request; a mismatch leaves the expected, actual and
difference pictures in `target/picture-failures/`.

The last command runs the layout tests: 7,695 picture tests, 949 more
that need CSS columns too, 578 size and position checks and 654 crash tests from web-platform-tests, fetched into `target/wpt` at a
pinned commit (about 300 MB, once).
Tests on the must-pass list (`engine/tests/wpt-layout/must-pass.txt`) have to pass, and
no page may crash the engine or take longer than 10 seconds. How to run one area, see
the pictures of a failing test and add tests to the list is in
`engine/tests/wpt-layout/README.md`. What each engine milestone reached, beside Edge's
result, is recorded in `docs/engine-milestones.md`. At the end of milestone 2 the owner judged
the live sites by the list in `validation/ENGINE_MILESTONE_2.md`.

Real sites are tested from saved pages, which lie in a private repository because they
belong to their sites; `engine/tests/saved-pages/pages.txt` has only their addresses, days
and checksums. The program in `engine/saved-pages/` saves them on Windows, slowly and
within each site's rules, and records what WebView2 shows for them with scripts off, with
its memory and times. `cargo run --release -p own-engine-saved-pages --no-default-features
-- judge` opens each page in the own engine and compares every word and picture with that
(needs the private repository). CI does so for every change of the own engine, and a page that
passed once has to go on passing. `tasks` in place of `judge` does the reading tasks on the
pages, following links, finding, copying and zooming, and compares with what WebView2
answered. On Windows `memory` in place of `judge` opens the pages in
page processes, after `cargo build --release -p rust-browser-page`, and compares the most
memory each takes with its budget: what WebView2 needs for the same page. How is in
`engine/tests/saved-pages/README.md`. `speed` times each page on Windows and compares with
the goals; pull requests show the times before and after the change and never fail for them.
About once a month a person runs `cargo run --release -p own-engine-saved-pages -- live` on
Windows, which opens the pages on their sites once, slowly, and says which are the same, have
new contents only, a changed layout, or are gone. Nothing scheduled runs it.

Every night a workflow on `main` also draws the other 14,982 public pages that run no
script, and fuzzes the HTML, CSS, PNG, JPEG, GIF, `data:` and web address readers, the reader of servers'
answers, the check that knows a picture by its first bytes and what the browser hears from
its network process and its page processes for 5 minutes each with
[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz), the only thing that uses nightly
Rust. An input that crashes one becomes a crash test in `engine/tests/crashes/`,
`fetching/tests/crashes/`, `request-rules/tests/crashes/` or `page-bridge/tests/crashes/`;
how is in
`engine/fuzz/README.md`.

`cargo test --release -p own-engine --test measure -- --nocapture` prints how long each
test page takes to open, draw, scroll and resize, and on Linux its peak memory, with a
process for each page. CI adds that table to the job summary. A page over its memory limit
(48 MiB, Long 96 MiB; on Windows 22 MiB, Long 64 MiB for a real page process) fails the test; times
never do. An optimised run also reads a book of our own with 164 large pictures
(`engine/tests/book/`) to its end, which may take 160 MiB.

Development uses feature branches and pull requests into `main`, with Conventional
Commits. See [CONTRIBUTING.md](https://github.com/Niithursan/RustBrowser/blob/main/CONTRIBUTING.md) for the workflow and release steps.
Toolchain version is recorded in `rust-toolchain.toml`; commit `Cargo.lock` updates.
The repository is [Niithursan/RustBrowser](https://github.com/Niithursan/RustBrowser).

Manual smoke checklist:

- Open HTTPS, follow a link, back, forward and reload; verify URL and button state.
- Focus a webpage and try every shortcut; edit the address without losing text.
- Try a fragment link or History API navigation and verify the address updates.
- Try a nonexistent domain and invalid/blocked schemes; verify readable feedback.
- Resize, minimize/restore and move between displays with different scaling.
- Restart with the same profile and check a non-sensitive test site's storage.

## Upstream references

- [Wry documentation](https://docs.rs/wry/0.57.1/wry/)
- [WebView2 best-effort suspension and resume](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_3)
- [Wry Windows extension](https://docs.rs/wry/0.57.1/x86_64-pc-windows-msvc/wry/trait.WebViewExtWindows.html)
- [winit documentation](https://docs.rs/winit/0.30.13/winit/)
- [WebView2 documentation](https://learn.microsoft.com/en-us/microsoft-edge/webview2/)

MIT licensed; see LICENSE. Dependencies retain their respective licenses.
