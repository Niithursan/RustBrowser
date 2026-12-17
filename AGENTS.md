# Rust Browser: Codex Engineering Instructions

## 1. Project Overview

Rust Browser is a custom desktop web browser built using Rust.

**Long-term objective:** Develop a secure, fast, lightweight, customizable browser capable of eventually replacing Firefox or Google Chrome for everyday use.

The project began with Wry/WebView2 for web rendering. Servo is a potential future rendering engine.

Always inspect the actual repository before making assumptions about the current architecture.

### Core Principles

- Reliability over feature quantity.
- Security and privacy by design.
- Maintainable, idiomatic Rust.
- Modular architecture.
- Minimal unnecessary dependencies.
- Performance-conscious development.
- Incremental releases.
- Continuous testing and integration.
- Preserve working functionality.

## 2. Repository Rules

### Branching Strategy

- `main` is the stable branch.
- Never develop new features directly on `main`.
- Create feature branches from the latest verified `main`.
- Submit changes through pull requests.
- Never merge pull requests without my explicit approval.
- Never force-push or rewrite published history without authorization.

Branch naming conventions:

- `feat/feature-name`
- `fix/issue-name`
- `refactor/component-name`
- `docs/topic-name`
- `test/component-name`
- `ci/workflow-name`

### Commit Standards

Follow Conventional Commits.

Examples:

- `feat(tabs): implement tab management`
- `fix(navigation): resolve back button issue`
- `refactor(engine): separate rendering interface`
- `test(session): add session restoration tests`
- `docs: update installation instructions`
- `ci: add Windows build validation`
- `perf(browser): reduce unnecessary webview creation`

Keep commits focused and descriptive.

Leave AI attribution off commits, pull request descriptions and GitHub comments: no `Co-Authored-By` trailers for an agent and no "Generated with ..." lines, whichever agent did the work.

Do not commit:

- Secrets or API keys
- Browser profiles or personal browsing data
- Build artifacts
- Temporary files
- Local environment configuration
- Debug logs containing sensitive data

## 3. Architecture Standards

Maintain clear separation between:

1. Application lifecycle and state
2. Browser tabs and navigation
3. Rendering engine integration
4. User interface
5. Settings and preferences
6. Persistent storage
7. Security and permissions

### Rendering Engine

- Preserve the existing working rendering engine unless a milestone explicitly requires a change.
- Avoid unnecessary coupling between browser logic and WebView2.
- Design interfaces that could support Servo in the future.
- Do not introduce Servo or rewrite the rendering engine without approval.

Avoid premature abstractions and unnecessary complexity.

## 4. Rust Development Standards

Write clean, idiomatic, maintainable Rust.

Requirements:

- Follow Rust naming conventions.
- Prefer strong types and explicit error handling.
- Use `Result` and `Option` appropriately.
- Avoid unnecessary cloning and allocations.
- Avoid `unwrap()` and `expect()` in recoverable production paths.
- Minimize shared mutable state.
- Keep functions focused.
- Document complex or non-obvious logic.
- Minimize `unsafe` Rust.
- Explain and document any necessary unsafe code.

Use `cargo fmt` and Clippy consistently.

Avoid introducing new dependencies when existing libraries or standard-library functionality are sufficient.

## 5. Testing Requirements

Every significant feature or bug fix should include appropriate tests.

Prioritize:

- Unit tests for business logic
- Integration tests for interacting components
- Regression tests for resolved bugs
- Edge-case and error-handling tests
- Manual GUI verification where automation is impractical

Before submitting a pull request, run:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all
cargo build
```

Adapt these commands to the actual workspace and supported features if necessary. Explain any deviations.

Never delete tests or suppress genuine errors simply to make checks pass.

Clearly distinguish tests that passed from tests that could not be run.

In native `winit`/WebView2 validation fixtures:

- Wait for observable browser/DOM state rather than fixed sleep delays.
- When calling `el.exit()` while a session is open, also set `ControlFlow::Poll` so `App::about_to_wait`'s `ControlFlow::Wait` does not block loop shutdown.
- Preserve the first recorded fixture error (`get_or_insert`) rather than overwriting it on later ticks.

## 6. CI/CD Standards

GitHub Actions is the project's CI/CD platform.

Pull requests should be validated through automated checks appropriate to the project.

Required checks:

- Rust formatting
- Clippy linting
- Automated tests
- Windows build verification

Where practical, also include:

- Dependency vulnerability checks
- Dependency caching
- Build artifact generation
- Release packaging

### CI/CD Rules

- Keep workflow permissions minimal.
- Use trusted, appropriately pinned GitHub Actions.
- Do not expose secrets in logs.
- Do not bypass failing checks.
- Do not claim CI is passing without verifying its status.
- Never publish a release automatically from an unreviewed feature branch.

Releases should use semantic versioning, such as `v0.2.0`.

## 7. Security and Privacy

Browser security is a fundamental project requirement.

Always:

- Treat web content as untrusted.
- Validate external inputs.
- Keep website content isolated from privileged native functionality.
- Restrict access to native APIs.
- Use HTTPS where appropriate.
- Handle permissions explicitly.
- Protect stored user data.
- Avoid recording sensitive information in logs.
- Store application data in appropriate user-specific directories.
- Avoid weakening browser security to fix compatibility problems.

Do not introduce insecure workarounds without explaining the risks and obtaining approval.

## 8. Performance Standards

Aim for efficient memory use, responsive navigation, and minimal unnecessary background activity.

Avoid:

- Unnecessary webview recreation
- Blocking operations on the UI thread
- Excessive disk writes
- Unbounded memory growth
- Unnecessary background tasks

Measure performance before claiming an optimization is successful.

## 9. Documentation Standards

Keep project documentation synchronized with implementation.

Update the README when changes affect:

- Installation
- Building and running
- Supported platforms
- Keyboard shortcuts
- User-facing functionality
- Configuration
- Known limitations

Maintain a changelog documenting meaningful changes.

Keep `PRODUCT.md` (product context) and `DESIGN.md` (chrome design system derived from shipped UI) aligned with the actual implementation.

Store all text files as UTF-8 without re-encoding, and never use em dashes in repository text files (`tests/source_text.rs` enforces both; use `" - "` in window titles).

Document important architectural decisions when needed.

Do not document planned functionality as though it already exists.

## 10. Development Workflow

For every new milestone, follow this sequence.

### Phase 1: Inspect

- Review the current repository.
- Check Git status and recent commits.
- Inspect relevant source files.
- Review CI/CD status.
- Identify dependencies and constraints.

### Phase 2: Plan

- Define the feature requirements.
- Identify affected components.
- Assess implementation risks.
- Define acceptance criteria.
- Identify necessary tests.

### Phase 3: Implement

- Create the appropriate feature branch.
- Make incremental changes.
- Follow existing conventions.
- Keep changes within the milestone's scope.
- Preserve existing functionality.

### Phase 4: Validate

- Run formatting checks.
- Run Clippy.
- Run automated tests.
- Build the application.
- Perform supported manual verification.
- Investigate regressions and failures.

### Phase 5: Deliver

- Update documentation.
- Create focused Conventional Commits.
- Push the feature branch.
- Open a pull request against `main`.
- Review CI results.
- Report outstanding issues.

Do not merge without approval.

## 11. Codex Operating Rules

When working on this repository:

1. Inspect existing implementations before modifying them.
2. Reuse working components rather than unnecessarily rewriting them.
3. Follow the current milestone specification.
4. Make reasonable implementation decisions autonomously.
5. Never perform destructive Git operations without explicit approval.
6. Never modify unrelated features without a clear justification.
7. Never claim functionality works without appropriate verification.
8. Report blockers and limitations accurately.
9. Prefer small, reviewable changes over large rewrites.
10. Keep `main` stable at all times.
11. Re-read `AGENTS.md` on every prompt and update `AGENTS.md` after each prompt whenever project state, milestones, workflows, or engineering rules change.

Do not ask for approval for ordinary, reversible implementation decisions already covered by the milestone.

Request approval for destructive operations, major architectural changes, and changes to established project requirements.

### Cross-Agent Continuity (Antigravity and Claude Code)

Development alternates between Antigravity and Claude Code on the same working tree:

- **Single instruction source:** Antigravity loads `AGENTS.md` directly; Claude Code loads `CLAUDE.md`, which imports `@AGENTS.md`. Put all repository rules and state updates in `AGENTS.md` so both agents stay synchronized.
- **Session handoff check:** At the start of a session after switching agents, inspect `git status`, `git branch -vv`, `gh pr list`, `AGENTS.md`, and `DEVELOPMENT_CHECKPOINT.md` (fetching `origin` when needed) rather than assuming local branches match remote PR heads.
- **Shared skills and artifacts:** UI design and audit skills (`impeccable` with its five `impeccable-*` subagents, and `hallmark`) are installed in `~/.claude/` for Claude Code and in `~/.gemini/config/plugins/rust-browser-skills/` for Antigravity. Both read and update the same repository files (`PRODUCT.md`, `DESIGN.md`, `.impeccable/`, and `docs/hallmark/`) and share `%USERPROFILE%\.impeccable`. Keep agent-local state (`.claude/`, `.impeccable/config.local.json`, `.impeccable/hook.*.json`) untracked.
- **Engineering skills:** Matt Pocock's skills (`mattpocock-skills` skill package, such as `tdd`, `diagnosing-bugs`, `triage`, `to-spec`, `to-tickets`, `code-review`) are installed globally for Claude Code and GitHub Copilot, and the repository setup reads the issue tracker and domain configuration under "Agent skills" below and in `docs/agents/`.

### Agent skills

#### Issue tracker

Issues live in GitHub Issues for `Niithursan/RustBrowser`, through the `gh` CLI. See `docs/agents/issue-tracker.md`.

#### Triage labels

The five default triage labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human` and `wontfix`. See `docs/agents/triage-labels.md`.

#### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repository root, created only when a term or decision is settled. See `docs/agents/domain.md`.

## 12. Definition of Done

A feature is complete only when:

- [ ] Requirements are implemented.
- [ ] Existing functionality is preserved.
- [ ] Relevant tests are added or updated.
- [ ] Automated checks pass.
- [ ] Supported build validation passes.
- [ ] Documentation is updated.
- [ ] Changes are committed.
- [ ] Feature branch is pushed.
- [ ] Pull request is opened.
- [ ] CI status is reported.
- [ ] Known limitations are documented.

Do not mark unverified requirements as complete.

## 13. Reporting Format

At the end of each development task, report:

**Changes**
- Features implemented
- Files/components modified
- Architectural decisions

**Verification**
- Tests run and results
- Build status
- CI/CD status
- Manual testing status

**Git**
- Branch
- Commit hashes
- Pull request URL

**Remaining Work**
- Bugs
- Limitations
- Recommended next steps

## 14. Long-Term Project Direction

The project aims to evolve through incremental releases:

- v0.1: Basic browser functionality
- v0.2: Tabs, keyboard shortcuts, search, session restoration
- v0.3: Bookmarks, browsing history, downloads
- v0.4: Privacy, permissions, profiles
- v0.5: Performance and interface improvements
- v0.6+: Potential Servo experimentation
- v0.18: Multiple normal windows (done)
- v0.19: Saved passwords, form autofill and bookmark import (done)
- v0.20: Ad blocking and a new layout (done; the release prepared for it was not published)
- v0.21: Reliability and chrome polish pass (toolbar polish, shield counts, vertical tabs, library sidebar, new-tab tiles, bookmarks bar, dropdown menus, permission prompt overlay, unified Settings panel, menu groups, notice levels, library/confirmations PR #45, chrome polish PR #46, cross-agent rules PR #49, Windows x64 installer workflow PR #37, `/impeccable polish` chrome refinement PR #50, and combined `/impeccable` harden/audit/layout/clarify/polish pass PR #52, persistent bookmark site icons with merged tab strip and flush window caption controls PR #53, and unbolded selected tab title with the live page behind dropdowns PR #54 merged on `main`)
- v0.21 profiles: separate profiles (process per profile, `--profile=<id>`, profile button, Settings > Profiles, launch picker) PR #55, product record PR #56 and chrome critique follow-up PR #57 merged on `main`
- v0.21.0: **published 2026-11-19**, the first release (qualified in PR #58, tag `v0.21.0` on `c7c9e15`, tag run 44447568537, publish run 44452459369). Its metadata states library schema 3 instead of 5 (accepted; fixed for the next release by PR #59)
- After v0.21.0: second chrome critique follow-up PR #61 merged; third chrome critique follow-up (equal-width tab strip, quiet lock for encrypted pages, shield only once a blocking extension is added, Menu New group, profile button only with more than one profile) PR #63 squash-merged on `main` as `e92daae`
- Fourth chrome critique follow-up (badge keeps its shape while loading, middle-click and a tab menu with Duplicate, Pin, Move, Close others and Reopen, Menu routes to Profiles and Extensions, plain outline shield) PR #65 squash-merged on `main` as `4d365f1`
- Bookmark menus (right-click a bookmarks-bar bookmark or folder, or a row in a folder dropdown: open in a new tab, window or private window, open all in tabs, edit, rename, delete, copy link, add bookmark or folder, manage) PR #67 squash-merged on `main` as `a454e41`
- Resize from every edge (Windows' invisible borders on the left, right and bottom of a restored window via a `WM_NCCALCSIZE` subclass; the top keeps the toolbar strip) PR #68 squash-merged on `main` as `2046726`
- Page-only fullscreen (HTML fullscreen hides the toolbar, tab column and library; `Full::Bare` layout; a 4-second "<host> is now full screen" notice drawn by the clipped toolbar view; `native_window::set_fullscreen_frame` makes a maximized window cover the whole monitor, which winit otherwise trims to the work area) and the blocker's own popup under the shield (`native_extension_popup`: the extension's `default_popup` page in a profile view, with a `chrome.tabs.query` shim so it acts on the current page; right-click keeps the details dropdown) on `feat/fullscreen-and-blocker-panel`. Follow-up: extension pages such as a blocker's dashboard (`openOptionsPage`, `chrome-extension://` tabs) do not open yet
- v0.22.0 release candidate (owner request 2026-11-22): `docs/release-v0.22.0` from `main` at `c062982`, version bump, release notes, vertical-tab row fix, installer upgrade baseline moved to the published v0.21.0 (`c7c9e15`); owner checklist items 39 to 42 added. Not tagged or published
- v0.22.0 tag (`631a555`, run 45231208255) stopped at `cargo audit` by RUSTSEC-2026-0594 (`cookie` 0.18.2, published 2026-11-23); not published. The tag stays. `claude/new-session-90a06p` bumps `cookie` to 0.18.3 and the version to 0.22.1
- v0.22.1 tag (`cdf2bb6`): tag run 45236099610 passed; the owner's publish run 45239524988 stopped when `native_newtab_tiles_and_background` failed once (attempt 1; attempt 2 cancelled); not published. The tag stays. PR #73 (`test/native-flake-waits`) makes that test and `native_profiles_switch_add_edit_and_delete` wait for state; the tile failure was not reproduced locally (20 runs). `docs/release-v0.22.2` stacks on it: version 0.22.2, release notes renamed to `v0.22.2.md`. PR #74 merged as `a57caea`; its CI failed on the bookmarks-bar test's settle deadline, fixed by PR #75 (`b4536e7`)
- v0.22.2: **published 2026-11-23** (tag on `b4536e7`, tag run 45269553809, publish run 45274478007; the first publish run 45272247238 failed once in `native_launch_after_a_crash_takes_over_the_profile`, not reproduced locally). Follow-up: find out why that test's saved session once lacked the launched link after a crash takeover
- Linux parity on `feat/linux-basic` (on `main` at `bebb22d`, v0.22.2; published 2026-11-24 as PR #77, squash-merged on `main` as `2ed7534`): WebKitGTK through wry with the same toolbar page and command protocol as Windows; owner decisions 2026-11-22: keep wry on both platforms (no CEF or Servo), drive the shield with WebKit content blockers on Linux (WebKitGTK cannot run extensions); owner decisions 2026-11-24: Linux gets every Windows-only part, saved passwords live in the desktop keyring (Secret Service through libsecret; this reverses the earlier decision to skip them), and the shield click on Linux is a native per-site switch (extension popups cannot run). Done: basic front end, shortcuts inside website views, toolbar IPC (trusted views load a private `rust-browser://` scheme; wry drops IPC from pages whose URL exceeds 64 KiB), the shared `src/layout.rs` table with tab and library columns, dropdowns over the live page (XFixes shape on wry's X11 container window), a find bar (Linux-only `find_text`/`close_find`), address-field clipboard, X input focus on the web view's own window, downloads (`src/linux_downloads.rs`: WebKit's own download signals, a GTK folder chooser per download, the shared `downloads::Staged` lease folders and no-overwrite publish, progress, cancel, stall check, Open folder through GIO; wry gives every view it builds a default handler that saves into ~/Downloads unasked, so each download's earlier `decide-destination` handlers are disconnected before the browser's own), permission prompts (`src/linux_permissions.rs`: WebKit's `permission-request` answered from remembered rules or the shared toolbar prompt; camera, microphone, location and notifications only, from HTTPS or loopback pages in the selected tab; WebKit has no user-gesture flag, so a turned-down request is denied quietly in that tab until it navigates; a camera request that also wants the microphone asks for each; revoking in Settings forgets the rule and closes the site's tabs). Camera and microphone are untested in the container (no devices). Clearing browsing data: the same Settings section and rules as Windows (every tab closes first, closed tabs are forgotten, Settings stays open), history and permissions through the library, cookies, site storage and caches through WebKit's website data manager (never the HSTS list), saved tabs through `Store::forget_session`; saved passwords and contact details through the keyring; a successful clear shows as information (Linux now has the `info` notice Windows has). Windows: normal windows share one process as on Windows (`Browser` holds `Vec<Win>` and dereferences to the window being handled; commands carry a `Source` window or tab; up to 8 windows, all saved with `other_windows`, restored with the last focused in front; Reopen closed window), private windows run in their own `--private` process (links after `--`). A second launch hands its links, or a request for a window, to the running browser through `src/linux_handoff.rs` (a 0600 Unix socket in `$XDG_RUNTIME_DIR` or a private `handoff` folder in the profile, the shared `handoff` format; SECURITY.md has its threat table). A private window's website views are related to one hidden anchor view, so its tabs share one in-memory WebKit context (wry otherwise gives each incognito view its own, which split sign-ins between tabs and left later tabs' downloads to wry's unasked ~/Downloads handler). Sleeping tabs: WebKitGTK cannot freeze a page, so a sleeping tab's view is closed and its WebKit session state kept; selecting it restores the back/forward list (scroll and form text came back in the container check) and reloads the page; the shared `background::Lifecycle` rules decide, plus audio and camera, microphone or screen capture; Settings shows a Linux sentence for this (`LINUX_TEXT` in `src/linux.rs`). Bookmark import: a GTK file chooser, then the shared `bookmark_import::read_file` and parser off the UI thread and the library worker's import. Profiles: as on Windows, each profile runs in its own process and folder (`profiles::dir`, its own lock and link socket); `--profile=<id>`; the start decision (`profiles::choose_start`), the arguments that start a profile (`launch::profile_args`) and the picker's page and choices (`src/picker.rs`) are shared with Windows; `src/linux_picker.rs` shows "Who's browsing?" on a plain launch with more than one profile (its own `rust-browser-picker://` scheme in an in-memory context, then starts the chosen profile and exits); the profile button, Settings > Profiles (open, add, edit, delete) and the profile name in the title; a private window is of its profile; checked under Openbox in Xvfb (picker, two profiles side by side, hand-off, refused unknown profile, add and delete). Shield: Add from folder takes the same unpacked extension as on Windows (such as uBlock Origin Lite) but uses only its declarative blocking rules: `src/content_rules.rs` translates the rulesets it turns on by default into WebKit content-blocker JSON (block, and allow as `ignore-previous-rules`, written in rising priority; anything WebKit cannot express exactly is skipped, never widened; Chromium's default types become one rule per filter followed by a per-level top-document exemption, which cut uBO Lite's compiled filter from 169 MB to about 60 MB), and `src/linux_shield.rs` compiles it through WebKit's `UserContentFilterStore` (C API via `webkit2gtk::ffi`) into the profile's `content-filters` and adds it to every normal website view; the shared manifest checks moved to `src/extension_manifest.rs`; the extension ID is Chromium's path-derived one; Linux keeps on/off in `SavedExtension.disabled` (WebView2 keeps it on Windows); a kept filter that cannot load is prepared again from the folder; no count (WebKit reports none), so the count switch is hidden and the shield and Settings texts say what Linux does (`LINUX_TEXT`). Checked in the container with the real uBO Lite (an `ad.doubleclick.net` image loads without it, is blocked after it is turned on, after being prepared at start, and after a restart) and the test blocker (added through the GTK folder chooser, turned on live, removed). Xvfb GUI checks must click into the page before pressing keys: without focus, F5 never reached the window and looked like a filter failure. Window menu: a GTK menu at the pointer on right-clicking the caption space (Restore, Minimize, Maximize, Close; winit has none on X11). Diagnostics: the shared local record in normal windows (start, failed loads, stopped pages, session, library, download and clearing failures, tabs that could not wake, unclean exit), shown in Settings > System and from a problem notice; a page whose web process ends says so, and a trusted view whose process ends reloads its local document. Per-site shield switch: "Block requests on <site>" in the shield panel; paused hosts in `Settings.shield_paused_sites` (Linux only) get no content filters, decided again when each page starts loading. Passwords and form data: `src/linux_forms.rs` and `src/linux_forms.js` (a form helper in its own WebKit script world in the top frame; page scripts cannot see it; messages bounded and from the view's own origin; HTTPS or loopback only), `src/linux_keyring.rs` (libsecret 0.4, asynchronous, items per profile digest), a key button and password panel in the toolbar (offer to save: Save, Never for this site, Not now; fill a login or contact details only when chosen there), `Settings.password_never_sites` (Linux only); checked in the container with GNOME Keyring (save, `secret-tool` shows the item, fill after reload, contact details saved and filled, clearing removes them, a probe page cannot see the helper). Linux clippy now passes with `-D warnings` (no unused toolbar command), and the Linux CI job installs `libsecret-1-dev`. Default browser: Settings > System > Make default browser writes `rust-browser.desktop` (http and https only, `%U`, New window and New private window actions) to the user's applications folder and sets it as the default for web links through GIO (`src/linux_default.rs`); checked in the container (`mimeapps.list` and `gio mime` name it, and `gio open` handed a link to the running browser as a new tab). Every toolbar command now has a Linux handler (no catch-all arm). README has a "Linux (from source)" section and CHANGELOG an Unreleased entry. Next: owner review of PR #77; packaging (an icon and a system-wide install) does not exist yet. Build and test Linux in an Ubuntu 24.04 container with `libwebkit2gtk-4.1-dev`, `libxkbcommon-x11-0`, `x11-utils` and Xvfb (WSL has no sudo); GUI checks must also run under a window manager (Openbox in Xvfb), because Xvfb alone hid a startup crash (winit counted WebKit's `GLXBadWindow` errors as its own; fixed by an Xlib error hook); the owner can run the container's build on the Windows desktop through WSLg (`-v /run/desktop/mnt/host/wslg/.X11-unix:/tmp/.X11-unix -v /run/desktop/mnt/host/wslg:/mnt/wslg -e DISPLAY=:0`); the image also needs `libsecret-1-dev`, and GUI checks of passwords run `gnome-keyring-daemon --unlock --components=secrets` inside `dbus-run-session`
- Windows fixes from daily use (owner report 2026-11-26) on `fix/tab-close-and-home` from `main` at `2ed7534` (PR #78, squash-merged on `main` as `2e3a3b2`): a click on a tab's close icon (the SVG, not the button padding) took pointer capture for dragging, so the click selected the tab (fixed with `close.contains(e.target)`; `native_one_click_on_the_close_icon_closes_the_tab` clicks the icon through CDP mouse input); Home took the view's old address on the next page event while the blank load was still starting, so the blank view showed (fixed with `Page::leaving_for_home` and `adopted_address`; `native_tab_sleep_resume_and_local_page_security` now checks the new-tab page after Home). Both tests failed before the fixes
- Built-in ad blocker on `feat/built-in-blockers` from `main` at `2e3a3b2` (PR #79, squash-merged on `main` as `36bbcd9`; owner request 2026-11-26): Windows embeds the official uBlock Origin 1.77.2 Chromium ZIP unchanged (`third_party/ublock-origin`, SHA-256 pinned and tested; `src/bundled.rs` reads it with `miniz_oxide`, the one new dependency, and unpacks it into `<profile>/built-in/ublock-origin`), added on first start and recorded as `SavedExtension.built_in`; Linux downloads hBlock's domain list (`src/hblock.rs`, `src/linux_blocker.rs`, libsoup through `soup3`; never shipped because some hBlock sources are non-commercial) weekly into three WebKit filters. `Settings.built_in_blocker` is on by default for new and existing profiles; turning it off or removing it keeps it off. Owner decisions 2026-11-26: uBlock Origin (classic, MV2) on Windows and hBlock on Linux; Windows private windows run extensions (the built-in one and the user's, re-added each time), which required giving up WebView2 InPrivate for private website views: they are now an ordinary WebView2 profile in the window's `private-contexts/private-<id>` folder (on disk while open, removed on close or at the next start), checked by `verify_private_storage`; the toolbar stays InPrivate. Measured: WebView2 adds but never runs an extension in an InPrivate profile; WebKit compiles hBlock's 419,949 domains in about 15 s into about 130 MB. Native fixtures run the built-in blocker only when they set `TEST_BUILT_IN`. Tests: `native_built_in_ublock_origin_blocks_and_turns_off`, `native_private_windows_run_extensions_and_the_built_in_blocker` (replaces `native_private_windows_never_run_extensions`), Linux container check (blocked in normal and private windows)
- Bug-hunt fixes (owner request 2026-11-26) PR #81, squash-merged on `main` as `16da6cd` (its first CI run failed once in `native_private_windows_run_extensions_and_the_built_in_blocker` after its 20-second wait; passed on re-run and 10 of 10 locally): Linux content rules use `if-frame-url`/`unless-frame-url` for Chromium's initiator domains on subresources (WebKit's `if-domain` checks the top document) and keep `if-domain`/`unless-domain` for frame documents (WebKit's frame URL for a frame document is the frame itself, measured), so rules with initiators are no longer merged, and a named host must end at the real host's end (`HOST_END`, `HOST_REST` in `src/content_rules.rs`), so a user name such as `allowed.test@` cannot satisfy an allow rule; both checked in WebKitGTK 2.52 by the ignored `linux_shield::tests::webkit_applies_frame_and_host_conditions` (run under Xvfb in the container; it fails on `main`'s translator). `PrivateLease::sweep` skips leases younger than `SWEEP_GRACE` (60 s), closing the window between a lease's folder and its lock. `bundled::unpack` keeps a complete copy of another release that is in use instead of failing. Known, not fixed: a request-domain rule's URL filter cannot match at the first character of the path (pre-existing narrowing), and `||host*` filters still accept a user name
- Linux packages (owner request 2026-11-26: a `.deb` for Ubuntu/Debian and a PKGBUILD for Arch, which the owner also uses) on `feat/linux-packaging` from `main` at `16da6cd`: `[package.metadata.deb]` in `Cargo.toml` (cargo-deb 3.8.0; `$auto` plus `libxkbcommon-x11-0` and `libx11-xcb1`, which winit loads at run time), `packaging/linux/arch/PKGBUILD` (`rust-browser-git`, builds the latest main; `build-from-checkout.sh` builds the current commit), both installing `/usr/bin/rust-browser`, `packaging/linux/rust-browser.desktop` (equal to `linux_default::desktop_entry("/usr/bin/rust-browser")`, tested) and the Windows SVG icon in `hicolor`; Make default browser uses an installed launcher that runs the same program instead of writing a copy, and otherwise also writes the icon. CI: the Linux job builds the `.deb` and installs it in a clean `ubuntu:24.04` container; a new `arch` job (`archlinux:base-devel`, updated, not pinned) builds, tests, installs and checks the Arch package; `ci_scope.py result` judges it. Both run `packaging/linux/check-installed.sh`. Checked locally: the `.deb` in a clean Ubuntu 24.04 container, and the Arch package built (with its tests), installed and checked in `archlinux:base-devel`; the PKGBUILD needs `!lto` (makepkg's GCC LTO breaks linking the bundled SQLite). Not done: packages attached to releases (the release workflow is Windows-only), an AUR upload, Flatpak. The owner tested the Linux build in a GNOME session in the Hyper-V VM over GNOME Remote Login (RDP); YouTube first stayed blank (no GPU in the VM); after `WEBKIT_DISABLE_DMABUF_RENDERER=1` was suggested the owner reported it working (which setting fixed it was not recorded)
- Linux focus highlight (owner report 2026-11-26: no ring when clicking the address field on Linux) on `fix/linux-focus-highlight` from `main` at `4d1808c` (PR #83, squash-merged on `main` as `6064566`): wry hosts each view in a GTK window around a foreign X window, which GTK gets no focus events for, so no view was ever "active" and WebKit matched no `:focus`/`:focus-within` styles and hid the caret. `activate` in `src/linux.rs` sends the view's GTK window a synthetic GDK focus-in (and the previous one a focus-out) on every click into a view and every `focus`; the winit window's focus changes follow. Checked under Xvfb with Openbox (click, Ctrl+L, new-tab field) and by the ignored test `the_view_that_takes_the_keyboard_is_in_the_only_active_window`. Owner decisions the same day: address-field suggestions get both inline completion and a suggestion list; the new-tab page redesign gets top sites tiles, a clock and greeting, recent pages as cards and background images (separate PRs)
- Address suggestions (owner request 2026-11-26: inline completion and a list) on `feat/address-suggestions` from `main` at `4d1808c` (PR #84, squash-merged on `main` as `8a18bfa`): `src/suggestions.rs` ranks candidates (visits weighted by age, bookmarks +3, addresses starting with the text doubled) and picks the inline completion (a site by the summed weight of its pages, or a page once `/` or a scheme is typed); `Database::suggest` gathers the first word's matches (300 visited addresses, 100 bookmarks); `Action::Suggest` (serde-skipped) runs on the library worker and answers in `Reply::suggestions` for the asking window (`revision` 0, so pending library replies are not dropped); toolbar `suggest` command, `ui::suggestions_script`, `#suggest-panel` listbox under `#location` reusing the dropdown machinery (backdrop kept clear). On Windows, opening a dropdown moves WebView2 focus to the toolbar, which blurs the whole document for a moment: the list closes only when focus moves elsewhere in the toolbar (`document.hasFocus()`). Also fixes Linux visits recorded with an empty or previous title (WebKit's title at load finish, and a title arriving within 20 s updates the visit). Tests: 11 ranking unit tests, `address_suggestions_come_from_history_and_bookmarks` (SQLite), native `native_address_suggestions_complete_and_list` (CI and release lists); Linux checked under Xvfb with local `*.test` sites
- New-tab redesign (owner request 2026-11-26; owner choices: "Centred clock" layout, "Drawn + your own" wallpapers, DESIGN.md "Merge") on `feat/newtab-redesign` from `main` at `4d1808c` (PR #85, squash-merged on `main` as `2b726d2`), built with the `impeccable` skill (code-led, finish review "fix" then six of eight fixes resolved, the card truncation it found fixed after): clock with greeting and date, the search pill with an in-field button, site tiles (favorites then `Data::top_sites`, the 10 most visited sites of 90 days, with bookmark icons), three recent cards on a 640px measure, drawn wallpapers Aurora, Dunes, Horizon, Contours (inline SVG, dark and light renditions, about 23 KB) and Your picture (`src/wallpaper.rs`: PNG, JPEG or WebP up to 6 MB, checked by its bytes, copied to `<profile>/newtab-image`; `ChooseWallpaper` and `RequestWallpaper` commands on both platforms; Windows `native_downloads::choose_picture`, Linux GTK chooser). The new-tab page asks the library to refresh when it shows. Tests: `wallpaper` unit tests, `top_sites_rank_recent_visits_by_site_with_front_page_names_and_icons`, the toolbar policy test now admits only self-contained SVG and checked picture URLs; screenshot tool `newtab_screenshots`. Not captured: the Customize panel open, private window, hover/focus, high contrast, narrow window
- Address draft fix (`main` CI on `2b726d2` failed in `native_tab_sleep_resume_and_local_page_security`: "Background render overwrote address draft") on `fix/address-draft-blur` from `main` at `2b726d2`: since PR #84, typing opens the suggestion list, and opening a dropdown on Windows blurs the whole toolbar document for a moment; the address field's `onblur` ended editing on that blur, so a render before focus returned (a title, a notice) put the page's address over the draft. `onblur` now keeps editing while the suggestion list is open and the document has no focus, and `hideDropdown` ends editing when the suggestion list closes without the field holding the keyboard (a press on the page). Tests: the sleep test waits for the list and records `editing` at each blur (fails 3 of 3 without the fix, passes with it); `native_address_suggestions_complete_and_list` also checks that a press on the page, after `MENU_FOCUS_GRACE`, closes the list and shows the page's address. Also seen on 2026-11-27 and not reproduced locally: `native_shield_panel_fits_a_narrow_window` once found no extension added after 20 s (6 of 6 locally), and the owner-build launch in the release job (`tests/owner_build.ps1:58`, no window and saved session in 20 s) failed 3 times across PRs #84 and #85 and passed on re-run (startup about 1 s locally). PR #86 squash-merged on `main` as `6c4ddcc` (CI 46037780516 green)
- v0.23.0 release candidate (owner request 2026-11-27: release candidates for Windows, Linux and Arch once `main` was green) on `docs/release-v0.23.0` from `main` at `6c4ddcc`: version 0.23.0, `release-notes/v0.23.0.md`; `.github/workflows/release.yml` (renamed Release) gains `linux` (ubuntu-24.04, uncached: Clippy, tests, `.deb` installed in a clean `ubuntu:24.04` and checked) and `arch` (`archlinux:base-devel`: `build-from-checkout.sh`, `pacman -U`, `check-installed.sh`) jobs, each running `packaging/linux/check-release-tag.sh` (the Windows job's tag rules in POSIX sh) and uploading `rust-browser-v<version>-linux-amd64.deb` or `rust-browser-v<version>-arch-x86_64.pkg.tar.zst` with a `sha256sum` file; `publish` needs all three jobs and checks exactly nine files and four checksums before `gh release create`; `validation/test_release_workflow.py` covers the new jobs. The Arch package keeps the name `rust-browser-git` (from the PKGBUILD). The installer upgrade baseline moved from v0.21.0 (`c7c9e15`) to the published v0.22.2 (`b4536e7`), with a new CI cache key. Owner checklist items 43 to 47 added. PR #87 squash-merged on `main` as `aaa7786`
- v0.23.0: **published 2026-11-27** (tag on `aaa7786`, tag run 46043510948, publish run 46045961398; the first release with Linux packages, nine files; the owner published without recording checklist items 43 to 47). The release `.deb` needs `libc6 (>= 2.39)` (built on Ubuntu 24.04), so it does not install on Debian 12 or Ubuntu 22.04; the README says so (PR #88, `docs/deb-glibc-note`). Follow-ups: the owner checklist on the published build; building the `.deb` on an older base would widen it
- Owner-build launch check (owner request 2026-11-27, after it failed for the fourth time, on `main` at `05875dd`) on `test/owner-launch-diagnostics` from `main` at `2857e2b`: `tests/owner_build.ps1` waited 20 s for the launched browser's window and `session.json` and said only "No owner window and persisted disposable session". The budget is now 60 s (`$startupSeconds`, also passed to `Assert-OwnerProcessImage`, whose default stays 20 s for `tests/owner_process.ps1`); every launch logs when the window appeared and the session was saved; a failure names the launch (portable or installed) and reports the window, `session.json`, whether the process exited (with its exit code), the profile's top-level entries and `local-diagnostics/journal.json` (codes and times only). The installed launch reuses the portable launch's profile, so its `session.json` already exists: a failure there means the window did not appear. Not reproduced locally (window 0.1 s, session 1.4 s); the PR's CI logged the portable launch at window 0 s, session 1.6 s and the installed at window 0.1 s, session 0 s. The same PR's first CI run failed in `native_imported_bookmarks_show_on_the_bookmarks_bar` ("invalid type: null, expected a string"): the native fixtures' script answers share `Probe.result`, and a click's late `null` answer overwrote the folder report asked for after it. `answer_slot`/`forget_answer` in `src/windows_validation.rs` now number the scripts asked for, so only the latest one's answer fills `result` (all eight sites)
- Black theme (owner request 2026-11-27, decided with `grill-with-docs`; prototype of three variants on the local branch `prototype/black-theme`, `b751d82`, owner chose A) on `feat/black-theme` from `main` at `d96d1a8`: `Theme::Black` (saved as `black`, after Dark in both theme menus; new profiles still start in Dark), every surface `#000`, neutral hairlines `#333333` and `#6B6B6B`, text and the amber signal inherited from Dark, a `#000` Windows caption, and the picker page's own Black colours; websites unchanged; Dusk and Panels look like Plain in Black (accepted). `GLOSSARY.md` (Theme, Black, Signal) is new
- Flicker fix (owner report 2026-11-28: a flash before a tab opens on switching tabs, opening a new tab and clicking buttons) on `fix/tab-switch-flicker` from `main` at `9f0f0b2` (PR #95, squash-merged on `main` as `f0f5a45`), found with `diagnosing-bugs`: `native_tab_switch_and_new_tab_show_no_flicker` reads the screen under the page area every few milliseconds (GDI `GetPixel` on solid `/solid.html?<hex>` fixture pages) through tab switches, a new tab, leaving it and opening and closing Settings, and fails on any read showing neither the old nor the new view; it refuses to run when another window covers the browser. Cause (confirmed by painting the window magenta and the views green: the flash took the window's colour): a WebView2 view just made visible or resized appears only with its next frame while a hidden one disappears at once, so the window's own white background showed for a frame (switch) or about 60 ms (new tab, panels). Fixes: `native_window::paint_background` paints the window class in the theme's `--surface` colour; on a tab switch `activate` stacks the new page behind the old (`engine::place_behind`) and hides the old one after `HANDOVER` (50 ms, `finish_handovers`); a tab asked to sleep during its handover is hidden first (WebView2 suspends only hidden views). No extra views are kept. Failed 6 of 6 runs before, passes after. `native_failure_reporting_tab_retirement_and_engine_restart` fails intermittently on `main` too (4 of 6 locally, "Retired view was destroyed before its delay"); not fixed here. Linux not examined Linux (owner request 2026-11-28) on `fix/linux-flicker` from `main` at `f0f5a45`: the Linux check `validation/linux_flicker/run.sh` (Xvfb with Openbox in the Linux image; `grab.c` reads pixels with `XGetImage` in a tight loop, `flicker.py` judges each step; tab switches, a new tab and closing it, History opened, closed and opened again) flashed black on every step; WebKit's GPU surface draws black for 30 to 90 ms after a view is shown again (shorter with `WEBKIT_DISABLE_COMPOSITING_MODE=1`, and painting the windows magenta did not change it), and wry's container windows are created black. Fix in `src/linux.rs`: `layout` compares `Shown` (selected tab, page shown, tab column, library panel, fullscreen) with the last layout and, on a change other than fullscreen, `Shaper::freeze` copies the window's pixels (`XCopyArea` with `IncludeInferiors`) into a child window above the views for `FREEZE_HOLD` (120 ms; `FIRST_FRAME_HOLD`, 350 ms, after `ensure_side` built a column), re-raised every tick because GTK raises a view it shows from its own main loop, with an empty XFixes input region (a copy that took the pointer made the browser lose `Ctrl+2`/`Ctrl+3` presses afterwards); `thaw` frees it from `about_to_wait`; `keep_pixels` gives each shown view's container and WebKit's window inside it no background, so X never clears them to black. Checked in Xvfb with Openbox only (not under a compositor or XWayland); not in CI (the Linux CI job has no display); dropdown menus and fullscreen are not held
- `main` CI on `b6b3796` (PR #96, Linux only) failed in `native_address_enter_navigates_without_a_go_button` ("Enter did not navigate: rust-browser:new-tab"); on `test/enter-key-wait` from `main`, found with `diagnosing-bugs`: the fixture filled the field with `evaluate_script` (which returns before the script runs) and sent the DevTools Enter 300 ms later, and a busy, starting toolbar took the key before the script ran (a keydown recorder in the field script saw no key; value and focus were intact). Shortening the fixed waits failed 5 of 5 locally; the test now starts once the window is loaded and sends Enter only after the field script answers `ready` (20 of 20, 10 under full CPU load)
- Own engine planning (2026-12-11): the map "Build our own web engine: architecture and milestone 1" (#100) is fully decided; decision records 0003 to 0007 and the Engines glossary terms are on `main` (PR #138, `378d2a5`); the spec is #115 and its 22 tickets #116 to #137 (start with #116 and #117). The engine package lives in the `engine/` folder
- CI scope for the own engine (owner request 2026-12-11) on `ci/scope-engine-and-audit`: `ci_scope.py scope` also skips the platform jobs for changes only in `engine/` (plus unpackaged Markdown) until the browser's `Cargo.toml` names `engine` as a path dependency; `ci_scope.py deps` lets the required `audit` check pass without auditing on pull requests that change no `Cargo.toml`, `Cargo.lock`, `.cargo/` file, `rust-toolchain.toml`, `security.yml` or `ci_scope.py`; the scheduled audit runs daily instead of weekly. Prompted by RUSTSEC-2026-0649, -0650 and -0659 (`serde_json`) blocking a documentation PR; fixed by PR #139 (`28e2954`), which also had to move `ab_glyph` to 0.2.33 for `owned_ttf_parser` 0.25.3 on Linux
- Own engine prefactor (#117, PR #142, squash-merged on `main` as `c9601ba`): a Windows tab's page holds `TabEngine` (`src/tab_engine.rs`), for now only `System(Engine)`; `TabEngine` implements `ContentEngine`, which gains `set_area` (`PageArea`, logical pixels) for placing the page; WebView2-only features go through `TabEngine::system()` (`Option<&Engine>`), and app code decides what a tab without it does (`active_system`, `page_url`, `page_activity`, `resume_page`; only system-engine tabs sleep); native fixtures use the test-only `web()`. No behaviour change
- Own engine tracer (#116, PR #143, squash-merged on `main` as `f52b5ae` on 2026-12-11 after its Windows job failed twice in different native tests, `native_back_to_the_start_of_a_new_tab_shows_the_new_tab_page` and `native_bookmark_import_reaches_the_library`, with no browser code changed; passed on the third run): the `own-engine` package in `engine/` (a workspace member sharing `Cargo.lock`; the browser does not depend on it yet; `unsafe_code = "forbid"`; `engine/clippy.toml` refuses `Rc`, `Weak`, `Cell`, `RefCell` and `thread_local!`). A tracer HTML reader (`html.rs`, to be replaced by the standard tokenizer and tree builder), the generation-checked node table (`dom.rs`), default styles in a shared table (`style.rs`), block layout with lines by an explicit stack (`layout.rs`), the drawing list (`display.rs`) and our own accumulation rasteriser filling `skrifa` outlines (`raster.rs`, grey, quarter pixels sideways); public `Page` with `load`, `set_viewport`, `input` and `lookup` (nothing yet), `draw` and `next_event` (title). Liberation 2.1.5 Regular fonts in `engine/fonts/` (OFL, SHA-256 pinned in the tests). Picture tests in `engine/tests/pictures.rs` (1200x820 at scale 1 and 2; identical on Windows and Linux; `UPDATE_PICTURES=1` rewrites). CI: `ci_scope.py scope` also writes `engine=`, jobs Engine (Linux) and Engine (Windows), and `engine-result` in CI result
- HTML tokenizer (#125) on `claude/zealous-carson-yvnuix` (the cloud session's only push branch) from `main` at `f52b5ae` (owner 2026-12-11: keep working through the tickets after #143 without asking, except for something severe): `engine/src/html/tokenizer.rs` follows the standard's state machine (a loop, no recursion; UTF-8 only; `preprocess` turns CR LF and CR into LF), with the processing-instruction states the standard gained in 2026 (`<?target data>`, rules taken from the html5lib tests because html.spec.whatwg.org is not reachable from the cloud container); `engine/src/html/entities.rs` is the 2,231 named references, sorted for binary search (generated from markup5ever 0.14.1's copy of the standard's table). `engine/tests/html5lib/` holds the html5lib tokenizer tests at `c5495c5`; all 7,042 runnable runs pass with tokens, error codes and positions (columns in UTF-16 units; errors from look-ahead sit at the next character); exceptions in its README. Not yet used by page loading: the tree builder (#126) replaces `html::read`. Order chosen for the cloud session: the engine tickets #125 to #137 first (verifiable on Linux), the Windows page-process tickets #118 to #124 after
- HTML tree builder (#126) on `claude/zealous-carson-yvnuix`, stacked on #125 (the only push branch, so it joins PR #144): `engine/src/html/tree_builder.rs` builds the tree by the standard's insertion modes without recursion, with the 2025 customizable `<select>` rules (no "in select" modes; `<selectedcontent>` gets a copy of the selected option) and processing instructions placed like comments; the tokenizer's processing-instruction targets are now ASCII alphanumerics, `-` and `_` (others make a bogus comment; an `xml` target too). `dom.rs` now has namespaces, attribute namespaces, doctype, comment, processing-instruction and template-content nodes, quirks mode on the document, `previous_sibling`, `insert`/`detach` (a removed node keeps its number), `links()` and `verify()`. `html::read` uses the tokenizer and tree builder (the tracer reader is gone) and drops a leading UTF-8 byte order mark; SVG and MathML elements are not drawn. Limits: no element more than 512 levels below the document (every element opened goes on the stack so the insertion mode matches it; before each start tag the elements past 512 are closed as their end tags would and the mode is chosen again, which keeps the stack short; once the page is read, an element at level 512 keeps its text and its element children move out to follow it, in order, because `</form>` and the adoption agency can leave contents deeper than their place on the stack), 2 million nodes (`Event::Notice(Notice::TooLarge)`, the page keeps what it has); a stale number inside the structure stops the page (`Notice::BrokenStructure`, nothing drawn). Tests: the WPT tree construction tests (`engine/tests/wpt-tree/`, WPT `e6f4b94`, 2026-12-11: 1,767 without fragments, 14 script-on left out, all 1,753 others pass) and every prefix of each; generated pages for depth and node limits. Picture tests unchanged
- CSS reader (#127) on `claude/zealous-carson-yvnuix`, stacked on #126 (PR #144): `engine/src/css/tokenizer.rs` (CSS Syntax tokens, numbers keep their written form, unicode-range and the match tokens the tests expect), `engine/src/css/parser.rs` (component values kept flat: a block or function is one entry followed by its contents with a length, so nothing recurses or drops recursively; stylesheet, rule list, one rule, declaration list, nested block contents, one declaration, component values; `an_plus_b`), `engine/src/css/color.rs` (148 named colours, `transparent`, `currentcolor`, hex of 3, 4, 6 and 8 digits, `rgb()`/`rgba()` in both forms with transparency), `css::decode` (UTF-8 only, BOM dropped). Not used for styles until #128. Tests: css-parsing-tests at `203ce36` in `engine/tests/css-parsing/` (all 292 syntax cases that expect UTF-8 pass, the 13 other-encoding cases of `stylesheet_bytes.json` left out; all 566 named and hex colour cases), every prefix of each input through every entry point, 100,000-deep nesting, and rules without semicolons in linear time. Also on the branch: the owner's `20e3f15` (BOM and depth fixes), `7ea2417` (the `tests/recovery.rs` crash child could hold a dropped download lease, failing about 1 run in 100; the lease tests and the spawn now take turns) and `37799b8` (each select records its selected option; a 20,000-option select read in 69 s before)
- Selectors, cascade and computed styles (#128) on `claude/zealous-carson-yvnuix`, stacked on #127 (PR #144): `engine/src/css/selector.rs` (the milestone's selectors; anything else, such as `:hover`, namespace prefixes or `:nth-child(... of S)`, drops its rule and is named on the ignored list; at most 64 compound parts and 8 nested `:not()`, so matching recursion is bounded by the selector), `engine/src/style/matching.rs` (right to left with Servo's restart rules; sibling positions built once per page; HTML's case-insensitive attribute list; quirks mode compares classes and IDs without case), `engine/src/style/sheets.rs` (`<style>`, `<link rel=stylesheet>` without `alternate`, `media` attributes, `@import` without recursion: at most 16 deep and 256 sheets, cycles skipped, only before other rules; `@media` for `screen`, `print`, `all`, with `not`/`only`; a query with features never matches and is listed; at most 32 nested; rules indexed by their subject's ID, class or type, with ancestor hints that skip rules whose ancestors are absent), `engine/src/style/values.rs` (`display` block/inline/none, `color`, `font-family` mapped to the Liberation fonts by name or generic, `font-size` with keywords and the browsers' 13px `medium` for `monospace` alone, margins and the `margin` shorthand with all milestone units, `content` strings for `::before`/`::after`), `engine/src/style/default.css` (the HTML rendering section, limited to those properties), `style.rs` (cascade by origin and importance, specificity and order, `style` attributes after their tier's rules, `inherit`/`initial`/`unset`; styles shared through a hash map). Style sheets are handed in (`Resources { fonts, style_sheets }`, `StyleSheetFile`); addresses resolve simply (a scheme is kept, otherwise the base's last part is replaced) until links come. `Page::ignored` lists unsupported properties, values, selectors and rules (at most 200). Rules test page `engine/tests/pages/rules.html` with its sheets; `every_rule_on_the_rules_page_is_green` checks the whole page for red pixels; pictures `rules@1x.png`/`rules@2x.png` need the owner's approval beside Edge (Chromium in the container matched except bold headings, italics and the link underline, which later tickets add, and about 0.2 px more line spacing, which #130 handles). The first page's pictures are unchanged
- HTML review follow-up on `refactor/engine-html-review-followups` (PR #145, squash-merged on `main` as `944a8cd`; on `main` after PR #144 was squash-merged as `7477f17`; owner request 2026-12-13, from the `code-review` of PR #144): the tokenizer keeps parse errors, their codes and positions, `set_last_start_tag` and the Data and CDATA start states for tests only (`#[cfg(test)]`; pages never collect errors), so the blanket `dead_code` allowance is gone; `NodeTable::with_root` replaces an `unreachable!()`; `Node::links` names each number (`Link`); the adoption agency, `reconstruct_formatting`, foster parenting and the stack scans use `.get()` instead of indexing and clone a formatting tag once instead of twice; layout and style match every `NodeData` kind instead of `_`; a test checks that a body removed by `<frameset>` keeps its number; the html5lib README explains 6,824 tests and 7,050 runs; CHANGELOG has an engine entry. Not done: tag names stay strings (an interned name type is a larger change of its own)
- Block layout and the box model (#129) on `claude/zealous-carson-yvnuix` from `main` at `7477f17` (PR #144 merged; PR #147, squash-merged on `main` as `6b889c4`): `width`/`height` with minimums and maximums (percentage heights only against a known height; the root's containing block is the viewport), margins with `auto` centring and the over-constrained right margin giving way (CSS 2 10.3.3), padding, borders in all ten styles, `box-sizing`, `display: flow-root`, `background-color` (and `background` when it is only a colour); the canvas takes the root's background, or the body's. `engine/src/layout.rs` keeps page positions while it walks, because a box's top waits for margins that may collapse through it (siblings, first and last children, empty boxes; held apart by top or bottom border or padding, a set height, or a new formatting context: `flow-root` and the root element), and makes them relative to the parent at the end. Border widths snap to whole screen pixels (at least one). `engine/src/display.rs` paints backgrounds and borders of every block before any text (CSS 2 appendix E), with edges on whole pixels: sides of one plain colour meet square, others on the diagonal; `inset`/`outset`/`groove`/`ridge` shade like Chromium; dashes and dots fit whole along a side with one at each end (Chromium's gap choice), dots round from 3 pixels; `raster.rs` fills rectangles and smoothed polygons (`sqrt` only, no `sin`/`cos`). Default sheet adds list padding and the `hr` border. Boxes test page `engine/tests/pages/boxes.html`, pictures at 1200x2200 (the whole page) at scales 1 and 2, close to Chromium in the container (headings not bold yet); the First and Rules pictures moved because a first child's top margin now collapses through its parent (body and `h1`) and a last child's bottom margin through an auto-height parent, as in browsers. All need the owner's approval
- Locked-down page process (#118, owner request 2026-12-13) on `feat/engine-page-process` from `main` at `6b889c4`: two new workspace packages. `page-bridge/` is shared by the browser (a Windows path dependency) and the page program: `message.rs` (our own format: 20-byte header with magic, version, kind, process number, message number and length; nine kinds with a direction and a largest length each, checked before reading; UTF-8 checked; nothing to the browser carries a handle, file name or memory size), `session.rs` (the browser's rules: only `Started` first, confirmed only by `ERROR_ACCESS_DENIED`; numbered sizes, a picture for an old size ignored, one never set stops the process), `windows.rs` (the only new `unsafe`, each block with a `SAFETY` comment enforced by Clippy's `undocumented_unsafe_blocks`; `Launcher` makes the `RustBrowser.PageProcess` AppContainer profile only when it is missing, because measured concurrent `CreateAppContainerProfile` calls on an existing profile made page processes fail to start with error 2, copies the page program into a temporary folder granted to the container, and starts it as in the prototype: LPAC or AppContainer, filtered token, low integrity, Win32k disabled, no children, job, all read back while suspended; `SharedMemory` the browser makes with `copy_to`, never a reference; `GivenMemory` on the page side) and `host.rs` (`PageProcess`: reader and writer threads, so the caller never waits on a pipe; sends fonts as read-only shared memory, size and content only after the lockdown is confirmed; copies each picture and gives the memory back). `page/` is the page program `rust-browser-page.exe` (`unsafe_code = "forbid"`; its loop in `lib.rs` is tested on every system; `main.rs` opens the file it must be refused and reports the error). `src/own_tab.rs`: `OwnTab` implements `ContentEngine` (`HostPresented`, `Forwarded`; `load` refuses with "The own engine opens only test pages for now"; `set_area` resizes in screen pixels); unused outside its test until #119 adds the Menu item, page area window, `TabEngine::Own` variant and the installer's copy of the page program. Tests: message, session and page-loop unit tests; seam 2 `page/tests/page_process.rs` (the `rules` page's picture equals the engine's own; old size ignored; a hole opened in the lockdown on purpose is caught with nothing sent; close ends the process), all passing locally under LPAC and AppContainer; ignored native `native_own_tab_shows_a_test_page_from_a_locked_down_page_process` (needs `cargo build -p rust-browser-page`). CI: the engine jobs also check `page-bridge` and `rust-browser-page` (Windows with `PAGE_LOCKDOWN=appcontainer`), `ci_scope.py` runs them for `page/` and `page-bridge/` changes, the Windows and release jobs build the page program and run the native test under AppContainer; owner checklist item 48 runs seam 2 under LPAC. Known limits: one AppContainer for every page process (fine while all test pages are one site); a crashed browser leaves its staged copy in the temporary folder; memory, hangs and stopped pages are #120 and #121
- Own engine test pages (#119, owner request 2026-12-13) on `feat/engine-test-pages-menu` from `main` at `222992a` (PR #149, squash-merged on `main` as `d74afec` on 2026-12-13): `Settings.own_engine` (Settings > System > "Own engine (experimental)", off by default, saved only when on; hidden and refused in private windows; `test_pages::AVAILABLE` is false on Linux and in builds made with `RUST_BROWSER_PUBLIC_RELEASE` set, which the release workflow sets on the Windows release build, so public releases have no switch) adds "Own engine test pages" to the Menu's New group in normal windows. It opens `TabEngine::Own(OwnTab)` on the Start page. Shipped test pages moved from `engine/tests/pages/` to `engine/pages/` (`first.html` stays a test fixture) and gained `start.html` (pictures `start@1x.png`/`start@2x.png`, approved by the owner 2026-12-13); `src/own_engine.rs` builds the pages, their style sheets and the Liberation fonts into the browser and starts page processes (LPAC; `PAGE_LOCKDOWN=appcontainer` in tests); `src/test_pages.rs` names them (`rust-browser:test/<name>`, exact match only). `src/page_area.rs` is the page area: a child window (`WS_CLIPSIBLINGS`) showing the browser's copy of each picture with `SetDIBitsToDevice`; `tab_engine::place_behind` keeps the 50 ms tab-switch handover for any mix of engines through `engine::place_window_behind`. The address field is read-only in an own-engine tab (`ToolbarState.own_page`); `Navigate` there opens a new system-engine tab and Home a new tab. Session: `test_pages` beside `tabs` in each window snapshot (a test page tab is saved as a new-tab page in `tabs`, so 0.23.0 restores a new-tab page there); restored while the switch is on, dropped at start otherwise (Linux always drops); a saved name that is not a shipped page makes the window invalid. `Session::active_system` falls back to any system-engine tab, and a restored window whose tabs are all own-engine tabs gains a new-tab page, because start-up readiness waits on a system engine. Packaging: the ZIP and Setup now hold `rust-browser-page.exe` and `LICENSE-LIBERATION-FONTS.txt` (ten files; `package.ps1 -PredatesOwnEngine` packages the v0.22.2 upgrade baseline without them); CI and release build the page program in release mode. `ci_scope.py` no longer skips the platform jobs for `engine/pages/` or `engine/fonts/`. Tests: `test_pages`, storage and settings unit tests, session tests in `tests/session_windows.rs`, the page area through the updated `native_own_tab_shows_a_test_page_from_a_locked_down_page_process`, seam 3 `native_own_engine_test_pages_open_restore_and_drop` (switch, Menu item, Start picture in the page area, read-only address, typed address, tab switch handover, restart restores, switch off and restart drops; restarts run the ignored `own_engine_restart_child` in a child test process), both in the CI and release native lists under AppContainer; owner checklist item 49. Not yet: links, input, scrolling (#122 onwards), memory and hang limits (#121 and later)
- Stopped page (#120, owner request 2026-12-13) on `feat/engine-stopped-page` from `main` at `d74afec` (PR #150, squash-merged on `main` as `925f7e9`): an own-engine tab whose page process crashes, sends a message that fails a check (kind, length, order, process number, UTF-8 text, a picture for a size never set), cannot be locked down (set up or confirmed), or whose engine stops the page (`Notice::BrokenStructure`, now `host::Stop::BrokenStructure`: the host ends the process) shows a stopped page the browser draws in the page area (`PageAreaWindow::show_stopped`: GDI text in the theme's surface and text colours from `native_window::page_colours`, heading, one sentence per `own_tab::Cause`, hint; nothing from the page) and records only a code (`page_process_crashed`, `page_process_bad_message`, `page_structure_broken`, `page_lockdown_failed`). `OwnTab` keeps its content, a shared `Starter` (launcher and fonts, `Rc`) and the wake callback, so Reload (`NavigationCommand::Reload`) always closes the page process and starts a fresh one under the full lockdown with the last size; a start that fails gives a stopped tab instead of an error notice (only a page area that cannot be made fails). No automatic restart, no system-engine fallback. Misbehaving mode: the `misbehave` features of `rust-browser-page` and `page-bridge` (`Launcher::misbehave` adds `--misbehave=<name>`; `page_program::Misbehaviour`: `crash`, `bad-message`, `picture-not-fit`, `out-of-order`, `broken-structure`, each done in place of the first picture; `PageProcess::kill_for_tests`; `Launcher::staged_program`), enabled only by dev-dependencies (the page package depends on itself with the feature, the browser on `page-bridge` with it on Windows); the release workflow builds the page program without it, and a page program without it refuses the extra argument. Tests: page loop unit test for every misbehaviour; seam 2 in `page/tests/page_process.rs` (each misbehaviour stops with its cause and keeps no picture, a missing page program fails at "start the page process", each page process gets a new number), passing under LPAC and AppContainer; seam 3 `native_own_engine_stopped_page_and_reload` (a killed page process shows the stopped page and its code, Reload brings the Start picture back in a new page process, a moved-aside page program shows the lockdown stopped page with no process and no system engine). Native fixtures cannot share a test process (one event loop per process), so CI and release now run the two `native_own_engine_*` tests by full name. A local, ignored `test-profile/` folder (2026-11-28, uBlock Origin pages with em dashes) makes `tests/source_text.rs` fail in this working tree only; a clean checkout passes
- Hangs and the memory limit (#121, owner request 2026-12-13) on `feat/engine-hang-and-memory`, from `main` at `925f7e9` (PR #151, squash-merged on `main` as `e0d87cd`; first stacked on `feat/engine-stopped-page`): messages `Ping` (to the page) and `StillHere` (to the browser) with a number; `Session::next_ping` allows one unanswered question and refuses any other answer. `host::PageProcess` starts a clock thread that calls `wake` every `TICK` (1 s) while the process runs; each pump then reads memory, asks again once the last question was answered and decides `hung` (no start, answer or picture for the latest size within `HANG`, 5 s), giving `Change::Hung` and `Change::Responding`; `wait` restarts the 5 s, `close_hung` ends it as `Stop::Hung`. Memory: the job gets `JOB_OBJECT_LIMIT_JOB_MEMORY` at `MEMORY_LIMIT` (1 GiB); the page program's `#[global_allocator]` is `page_bridge::windows::PageAllocator`, which ends the process with `OUT_OF_MEMORY` when an allocation fails, read as `Stop::OverMemory`; `Child::memory` (`K32GetProcessMemoryInfo`, `PrivateUsage` plus `SharedCommitUsage`) once a second ends a process over 1 GiB. The browser dims the last picture (`PageAreaWindow::set_dimmed`) and the toolbar's `#hang-panel` dropdown under the site indicator asks "This page isn't responding" with Wait and Close page (`wait_for_page`, `close_page`; `ToolbarState.own_page_hung`; dismissing waits; Linux ignores both). New stopped-page causes `Cause::OverMemory` and `Cause::Hung`, codes `page_process_over_memory` and `page_process_hung`. `own_page` returns early when a pump brought nothing new (the clock wakes it every second). Misbehaving mode adds `hang`, `grow-memory` and `grow-shared-memory` (`page_bridge::windows::grow_shared_memory`), done by the page program's `main` after its first picture; `Child::suspend_for_tests` (Toolhelp threads) lets native tests stop a page process without a misbehaving page program. Tests: session and loop unit tests; seam 2 (an answering page is never hung; a hang after about 5 s keeps the picture, Wait, hung again, Close page; private memory past the job limit and shared memory past 1 GiB both give `Stop::OverMemory`; checked by removing the browser's memory reading: the job test still passes, the shared one fails); seam 3 `native_own_engine_hang_prompt_wait_and_close` (about 20 s: dimmed picture and prompt with Wait focused, Wait clears it and it returns 5 s later, resumed threads clear it, Close page gives the hang stopped page and its code), in the CI and release native lists
- Scrolling, resizing and display scale (#122, owner request 2026-12-14) on `feat/engine-scroll-and-resize` from `main` at `e0d87cd` (PR #152, squash-merged on `main` as `745ed01`): engine `Input` (`Wheel`, `Key` with `Modifiers`, `Text`, `PointerMoved`, `Focus`; only wheel and scroll keys do anything), `Event::Scrolled { y }`, `Page::background`; scroll position in CSS pixels, clamped to `LayoutTree::height` (lowest edge of any box or line) at each layout and turned into whole screen pixels only for `raster::draw`; arrow 40 px, Page Down and Space 7/8 of the area; vertical only. New messages: to the page `Key`, `Text` (4,096 bytes), `PointerMoved`, `Wheel`, `Focus`; to the browser `Scrolled`, `MotionHandled`, and the background colour in `Picture`. `session::Session` merges pointer moves (latest) and wheel turns (sum) until every one sent was answered with `MotionHandled`; a key sends what is merged first; `host::PageProcess` drops input (all but focus changes) before the lockdown is confirmed and while the page is hung. `src/page_area.rs` takes real keyboard focus (click, tab selection, `wants_focus_back` when the browser window comes back, since Windows focuses the top-level window; the toolbar gets it instead while a dropdown such as the hang prompt is open); its window procedure offers each key to `Listener::shortcut` (`ui::shortcut`, as in WebView2 views) and queues the rest for `OwnTab::pump`. Ctrl with the wheel is dropped until zoom (#124); the reported scroll position is kept for history (#123). Tests: `engine/tests/scrolling.rs` (a scrolled picture equals the same rows of a taller one), message, session and loop unit tests, seam 2 `wheel_and_keys_scroll_the_page_and_a_new_size_keeps_the_position`, the page area in `native_own_tab_...` (shortcut kept, UTF-16 halves, background around the old picture), seam 3 `native_own_engine_scrolls_and_resizes` in the CI and release lists. Known: `style::tests::many_elements_and_rules_style_in_reasonable_time` takes 4.4 s alone in a debug build on the owner's PC and can fail its 5 s limit when the whole suite runs, also on `main` at `e0d87cd`
- Links, titles and history (#123, owner request 2026-12-14) on `feat/engine-links-and-history` from `main` at `745ed01`: `engine/src/lookup.rs` (`Page::lookup` gives the topmost text node with the nearest position between characters as a byte offset, else the topmost box, else the root element; text wins over boxes because it is painted after them; the laid-out `LayoutTree` is kept for it and `TextPiece` has a `width`); `Input::PointerPressed`/`PointerReleased` on the same `<a href>` give `Event::LinkFollowed(address)`; `Page::start_at` opens a page part way down. Addresses still resolve simply (`sheets::resolve`, now with `#`, `?` and empty ones). Messages: `Content` carries a page number and a scroll position; new `PointerButton`, `PageOpened` and `LinkFollowed`. `Session` ignores what a page process says until it opened the latest page (a late picture only gives its memory back) and stops one that follows more links than it was sent clicks. `test_pages::History` is the tab's list (50 pages, address name and last reported scroll; a link to the page shown adds nothing); `OwnTab` holds it, keeps the same page process between test pages (one site) and starts a fresh one when the old one stopped or hangs; Stop before the first picture closes the page process and empties the page area; all input but focus is dropped while a page loads, and `Session::next_page` forgets merged moves and wheel turns, so nothing meant for the page before moves the next. `app.rs`: `follow_own_page` copies address, ways and loading state; `own_page` checks links with `test_pages::name`. Not done: fragments (`#part` is refused like any other address), keyboard and middle-click on links, a hand cursor, saving the list with the session. Tests: `engine/tests/links.rs`, `lookup` unit tests, message, session, loop and history unit tests, seam 2 `a_clicked_link_is_only_reported_...`, Stop and Back in `native_own_tab_...`, seam 3 `native_own_engine_links_and_history` in the CI and release lists (its refused link comes from `OwnTab::load_for_tests`, as no shipped page has one)
- Tab life of own-engine tabs (#124, owner request 2026-12-15) on `feat/engine-tab-life` from `main` at `5a99de0`: zoom commands are refused with `own_tab::NO_ZOOM` as the notice (Ctrl with the wheel goes to `Listener::shortcut` as Ctrl and plus or minus); new message `Hidden` to the page (the page process drops its `Area`; the next `Size` brings a picture again) sent by `PageProcess::hide`, called by `OwnTab::give_up_picture` once the tab was hidden by `set_visible(false)`, its page has loaded and it answers; `set_visible(true)` sends the last size again. `finish_handovers` keeps the page before in front while the shown own-engine tab `awaits_picture`, at most `HANDOVER_LONGEST` (500 ms); switching on before that picture came leaves the same page in front of the next tab. A page opened while its tab is hidden draws once, which ends its load, then gives that picture up. Tests: `engine/tests/zoom.rs` (scale 1 at zoom 200% equals scale 2 on every shipped page), page loop unit test, seam 2 `a_hidden_page_gives_up_its_picture_memory_and_comes_back_as_it_was` (the process's memory falls by two pictures), `native_own_tab_...`, seam 3 `native_own_engine_zoom_hiding_dropdown_and_fullscreen` in the CI and release lists. Moving a tab to another window was split out as #154 (owner decision 2026-12-15): the browser cannot move any tab between windows yet. Known: `native_own_engine_scrolls_and_resizes` failed 4 of 40 local runs, as often on `main` at `5a99de0` ("Opened at 0, focused: false" or phase 5, when the test window does not get the keyboard); not fixed here
- Own engine text (#130, owner request 2026-12-15) on `feat/engine-text` from `main` at `2107c8d` (PR #156, squash-merged on `main` as `8843fbd`): `engine/src/flow.rs` builds a flow tree once per page (boxes and paragraphs; white space collapsed, case changed, every byte knowing the node's byte it came from; runs by node, font and script; chunks between the places a line may end, from `icu_segmenter` without dictionaries), `engine/src/text.rs` shapes runs with `harfrust` 0.16 (no `parley_engine`; always left to right), `engine/src/lines.rs` fills and aligns lines, `engine/src/layout.rs` walks the flow tree with explicit steps and lays inline blocks out on their own first (shrink-to-fit widths measured bottom-up, only on pages that have any). `LayoutTree::painted` gives the one painting order that drawing and lookup share. `TextPiece` and `Step::Glyphs` keep node, pseudo-element and byte range; `TextPiece::letters` the edge of every grapheme. `engine/src/shapes.rs` keeps at most 8 MiB of letter shapes per page, least recently used dropped first. Twelve Liberation 2.1.5 fonts (`Fonts::NAMES`, the same order as `page_bridge::message::FONT_FILES`, tested); eight of them have a blank for missing characters, so `raster::missing` draws the empty box. Rounding follows Chromium, measured in Edge with the Liberation files as web fonts: ascent, descent and gap in whole screen pixels, line heights in 64ths of a screen pixel rounded down, text lines a tenth of the font size thick. New Article test page (`engine/pages/article.html`); all stored pictures changed (bold headings, kerning, underlines, line spacing); the owner approved the ten pictures on 2026-12-15. Not done: underlines skipping descenders, `text-decoration-style`, small caps, justified lines with tabs, fallback fonts
- Own engine positioning, floats and painting (#131, owner request 2026-12-15) on `feat/engine-positioning` from `main` at `8843fbd` (PR #157, squash-merged on `main` as `b977ddc`): `engine/src/floats.rs` places floats and gives the room beside them (each side keeps its floats in the order of their tops and in groups of 16, so many floats stay fast), `engine/src/paint.rs` gives the one painting order (CSS 2 appendix E, by an explicit work stack) that drawing and lookup share, and `engine/src/layout.rs` lays every block formatting context (floats, inline blocks, `flow-root`, `overflow: hidden`, boxes out of the flow) out on its own first and then places it; one beside floats is laid out again while it grows into a float, within a limit for the whole page (`AGAIN`, 16 times the page), past which it may lie under one. `FlowTree` gained `layers` (elements that paint on their own, with their stacking context) and what contains each box out of the flow. `overflow: hidden` on the root element or the body goes to the page area, which then does not scroll. `position: sticky` and `overflow: scroll` and `auto` are dropped as unsupported values. `raster.rs` fills only the visible part of a shape, letters over 512 pixels included and not cached; an opacity group is drawn over a saved copy of the picture and then mixed, and past 256 MiB of copies each step fades on its own. New Magazine test page (`engine/pages/magazine.html`, linked from Start), pictures `magazine@1x.png`/`magazine@2x.png` new and `start@1x.png`/`start@2x.png` changed (the new link): they need the owner's approval; the others are unchanged. Compared with Edge by random pages (a script outside the repository, 400x300, Liberation Mono): 1.5 to 3% of deliberately nested pages still differ in a box, mostly floats inside shrink-to-fit inline content, negative margins in shrink-to-fit widths and absolute boxes in an inline element split over lines; none differed in painting alone. #135 and #137 measure this properly
- Own engine lists, counters and generated content (#132, owner request 2026-12-15) on `feat/engine-lists` from `main` at `b977ddc` (PR #158, squash-merged on `main` as `db40c1b`): `engine/src/counters.rs` counts (`counter-reset`, `counter-increment`, scopes, the `list-item` counter with HTML's `start`, `reversed` and `value`) and writes numbers in CSS 2's `list-style-type`s; `engine/src/flow.rs` walks the page once with those counters and the quote depth and makes the text of `content` and of markers. A marker inside is the item's first text; one beside it is a line of its own (`FlowBox.marker`) that `engine/src/layout.rs` places. CSS 2 leaves that place open, so it follows Edge, measured: the marker stands on the first line in the item, whichever box that is in, and moves down the item's child that holds the line when the marker needs more room above; an item with nothing but floats has an empty line; one with only boxes without lines has its marker at its top and is at least as tall; the first baseline of a box that cuts its contents is no lower than its bottom; only floats before the item move its marker sideways. Bullets are drawn shapes (`lines::Bullet`), not letters. `Floats::closed`: an empty line (also a plain `<br>`) stays beside a float that covers everything, unless floats from both sides reach past each other. New Lists test page (`engine/pages/lists.html`); pictures `lists@1x.png`/`lists@2x.png` new and `start@1x.png`/`start@2x.png` changed (the new link), approved by the owner 2026-12-16. Compared with Edge by random list pages (a script outside the repository, 150x120 each): about 1% of the cells differ, none of them by a list rule on ordinary content. Known differences: text that cannot wrap (`white-space: pre` or `nowrap` on the block) goes below a float it does not fit beside, as CSS 2 says, where Edge leaves it there (since #131); floats without a height and columns without a width (since #131); an indented item with nothing but a float as wide as itself; an item whose only content is a block without text inside an inline element; a floated item is not widened by its marker; list items outside any list are numbered through the page whatever their depth (Edge starts again in each parent); a page's own `list-item` counter changes the markers (as CSS Lists says, Edge ignores it); `counter(c, square)` writes U+25AA (Edge draws U+25A0). Limits: `content` makes at most 1 MiB of text a page (`MOST_TEXT`), one `counter-reset` or `counter-increment` names at most 100 counters of at most 256 bytes, and styles tell `content`, `quotes` and counter lists apart by the declaration they came from, not by hashing what it says for every element. Not done: pictures as bullets, `::marker`, `<summary>` markers, letters for Armenian and Georgian numbers, quote marks by language
- Own engine pictures (#133, owner request 2026-12-16) on `feat/engine-pictures` from `main` at `db40c1b`: `engine/src/image.rs` decodes PNG files with the `png` crate (now a dependency, no longer only of the tests) to 8-bit RGBA inside `catch_unwind`, with the size checked first (16,384 pixels a side, 256 MiB decoded for a page) and text and colour profiles skipped, and only for pictures and backgrounds outside `display: none`, and scales them (an average when shrinking, a mix of the nearest four pixels when growing; whole scaled copies are kept within 64 MiB and 256 entries, one of which little shows is scaled only as far as it shows). `Resources` has `images` beside `style_sheets`, both lists of `PageFile`; `page_bridge::message::Content` has the same (at most 256 pictures, all inside `MAX_CONTENT`), and `src/own_engine.rs` builds every PNG in `engine/pages/` in. `style.rs` gives a missing `<img>` its parts (`PictureFrame`, `PictureIcon`, `PictureText` pseudo-elements), `flow.rs` makes `<img>` an inline block (or its own block) with a `Picture`, `layout.rs` sizes it (`Sizing::fit`, CSS 2 10.4's table), `paint.rs` paints it with the text, and `display.rs`/`raster.rs` draw `Step::Picture` for pictures and background tiles. Measured in Edge: a missing inline picture with an `alt` ignores its width and height, any other display keeps them and cuts; without an `alt` and with both sizes it is a frame; picture edges and the first background tile go to whole screen pixels. Also fixed, found by the comparison: an inline element continued after a block inside it got its left edge again. New Pictures test page (`engine/pages/pictures.html` with nine PNG files drawn for it, one damaged on purpose, and one name that has no file); pictures `pictures@1x.png`/`pictures@2x.png` new and `start@1x.png`/`start@2x.png` changed (the new link): they need the owner's approval. Compared with Edge by random pages: 2% of the cells differ without missing pictures (as after #131, none by a picture rule), 3.5% with them. Known differences: the icon is our own; a damaged file shows as missing where Edge shows nothing or the part it read; a repeated or fixed background at a fraction of a pixel stays sharp where Edge blurs it; a missing picture with `overflow: hidden` or in an indented line can stand a few pixels off. Not done: other formats, `srcset`, `background-size`, `-origin` and `-clip`, positions of three or four words, more than one background, gradients, `list-style-image`, `content: url()`, colour profiles. Tests: `engine/tests/images.rs` (edges and counts from Edge, hostile files and sizes), seam 2 in `page/tests/page_process.rs` (the Pictures page equals the engine's own picture), seam 3 `native_own_engine_shows_the_pictures_page` in the CI and release lists
- Own engine layout tests (#135) on `feat/engine-135-layout-tests` (for the integration branch `feat/engine-milestone-1`): the workspace package `own-engine-layout-tests` (`engine/layout-tests/`, program `layout-tests`) runs web-platform-tests at the commit in `engine/tests/wpt-layout/commit.txt` (`4cbaf9e`, the research's), fetched sparsely into `target/wpt` with `--fetch` (only the kinds of file it reads; `.git` is removed and `fetched.txt` says what is there), against the must-pass list `engine/tests/wpt-layout/must-pass.txt`. How to use it, with one area, pictures, `--update-list` and `--full` (also every other script-free page, for #136): `engine/tests/wpt-layout/README.md`. It finds tests by the manifest tool's rules and features by the research script's, both without the engine's own readers, and gives exactly the research's sets: 28,413 picture tests, 22,578 without scripts, 4,526 that count, 654 crash tests. Pages are drawn in worker processes (10 s for a test and its references, `LIMIT`); a picture on which nothing was drawn fails. The engine gained `Page::missing_files` (the style sheets and pictures a page names that it was not handed) and the feature `layout-tests` (`Tree` and `Page::from_tree` for XHTML read with `quick-xml`, `Fonts::with_ahem`), which only the runner turns on. First full run: 4,082 of 4,526 pass (90.2%), no crash or hang in all 23,232 pages, the same results on Windows and Linux, about 6 s for what a pull request runs and 20 s in full on the owner's PC. Ahem is read from the checkout, not copied into the repository. CI: both engine jobs run it in a release build after their tests, with the checkout cached by the commit
- Own engine nightly run and fuzzing (#136) on `feat/engine-136-nightly-and-fuzzing` (for the integration branch `feat/engine-milestone-1`): `.github/workflows/engine-nightly.yml` (daily on `main`, by hand on any branch once it is on `main`; read-only; not a required check, opens no issue) runs the layout tests with `--full` on Linux and fuzzes the HTML, CSS and PNG readers for 5 minutes each. `release.yml` has an `engine` job (the engine packages' tests and the `--full` run on Windows and Linux), which `publish` needs. `--full` also reports whether the share reaches milestone 1's 75%, enforcing nothing. Fuzzing: `engine/fuzz/` (cargo-fuzz 0.13.2, libFuzzer), a workspace of its own with its own `Cargo.lock` (audited by `security.yml`) and a nightly Rust pinned in its `rust-toolchain.toml`, used nowhere else; `run.sh READER [SECONDS]` is what CI runs too. Each input becomes a page that is loaded, drawn and scrolled by `engine/tests/crashes/readers.rs`, which the crash tests (`engine/tests/crashes.rs`, files in `engine/tests/crashes/<reader>/` without an extension, in every engine pull request) share; how a find becomes a crash test is in `engine/fuzz/README.md`. A panic counts also when the engine catches it, except inside the PNG decoder's crates, which may panic on broken files. PNG checksums are made right before reading, because fuzzing builds skip them and others do not. libFuzzer with several processes goes on after a hang unless told otherwise (`-ignore_timeouts=0`) and passes over a crash among its seeds, so `run.sh` also looks into `artifacts/`. The HTML and CSS readers are fuzzed without the address sanitizer (our code has no `unsafe`; several times faster). First runs: 5 minutes each, one find (a PNG size multiplied before it was checked, fixed). Inputs are at most 1 to 4 KB, so fuzzing does not find what is slow only for large pages; those are the layout tests' and the limit tests' work
- Then: daily use by the owner
- First tagged release: when the owner decides the browser is ready; not tied to a version
- v1.0: Daily-use release candidate

These milestones are planning targets, not guarantees of completed functionality.

Future releases may revise the roadmap based on technical findings.

**Always prioritize stability, maintainability, and security over release speed.**