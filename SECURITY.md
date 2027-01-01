# Security

## Own engine: threat list (development builds only)

What the own engine defends against when it opens real websites, what stops each threat,
and which tests show it. The three sections after this one have the details. Nobody outside
the project has reviewed any of it. Agents that had not written it attacked it on 2026-12-23;
what they tried and found is in `docs/research/engine-attack-review.md`.

**Who attacks.** Any website, the servers its pages take files from, and anyone on the
network in between. **What is protected:** the person's files, accounts and other programs,
the computers in their network, what they read on other sites, and the browser itself.
**Not defended against:** a program that already runs as the same person, or a Windows that
was taken over.

| Threat | What stops it | Tests |
| --- | --- | --- |
| A page takes over its page process through a fault in a reader of HTML, CSS, text or pictures | The engine and the page program have no `unsafe` of their own, and every reader of a page's bytes that exists so far is fuzzed every night. The page process has no network, files, windows or child processes, makes no code while it runs, and has a container of its own. If any part of that cannot be confirmed, the page does not open | `a_page_process_has_no_network_no_windows_and_no_child_processes`, `a_page_process_reaches_no_other_and_writes_nowhere`, `a_page_process_makes_no_code_and_loads_no_library_that_others_could_write`, `a_lockdown_of_which_any_part_is_missing_keeps_the_page_closed`, `a_hole_in_the_lockdown_is_caught_and_nothing_is_sent`, `page/tests/containers.rs`; the full lockdown is owner checklist item 48 |
| It attacks the browser with what it sends | A fixed list of messages, each with a direction and a largest length, checked before use; any that a correct page process could not send ends it. The browser makes the picture memory and copies from it. What waits in the browser has a limit in both directions | `a_message_out_of_order_stops_the_page_as_a_bad_message` and those beside it, `page/tests/flood.rs`, `page-bridge/tests/crashes.rs`; fuzzed every night |
| A server takes over the network process through a fault in HTTP or TLS | `ureq` and `rustls` forbid `unsafe`; C code is only in the cryptography. A container of its own with exactly four permissions and the page process's restrictions, confirmed at each start. The browser decides about every request and checks every message | `with_a_permission_missing_or_one_too_many_nothing_opens`, `with_a_restriction_missing_nothing_opens`, `it_makes_no_code_and_loads_no_library_that_others_could_write`, `it_makes_no_windows_starts_no_programs_and_opens_none_of_the_persons_files`, `a_message_that_no_correct_network_process_sends_ends_it`; the full lockdown is owner checklist item 55 |
| Someone in between, or with a withdrawn certificate, poses as a website | Only `https`, checked by Windows, and the certificate has to list the site; no way to go on after a bad certificate, and no second try with less protection | `a_server_is_only_believed_with_a_good_certificate`, `a_certificate_that_is_not_checked_in_time_counts_as_bad`, `real_revoked_certificates_are_refused_and_a_normal_site_is_accepted` |
| A page makes the browser contact the home network or this computer | Only public addresses on port 443, and none in the same network as this computer, where IPv6 gives every device a public one. A name is looked up once and exactly the address that was judged is contacted; every redirect is judged again, and so is what a certificate has Windows ask for | `a_name_that_leads_outside_the_public_internet_is_not_contacted`, `a_redirect_is_judged_like_any_other_address`, `the_address_judged_is_the_one_contacted`, `a_certificate_has_nothing_asked_of_a_private_address`, `a_name_that_leads_to_a_private_address_or_a_neighbour_is_not_contacted`, `it_learns_all_of_this_computers_own_addresses` |
| A page contacts servers in ways the person does not expect | Only style sheets and pictures are ever asked for; icons, `preload`, `preconnect` and `ping` cause no request | `a_page_causes_no_request_but_for_its_style_sheets_and_pictures` |
| Sites recognise the person or learn what else they read | No cookies, no referring page, the same few headers for everyone, though the browser's rare name is among them (see below). Connections and files kept for later belong to one tab and one site, and Windows' check of certificates remembers nothing a site could use as a mark | `a_page_arrives_and_its_request_says_only_what_the_spec_lists`, `tabs_and_sites_share_no_connection`, `files_are_kept_only_while_the_tab_stays_on_the_site`, `whatever_a_tab_found_the_next_one_asks_for_the_same_again` |
| One site reads another's pages or files | A page process holds one exact site; another gets a new one. A file whose server keeps it to its own site is missing elsewhere | `native_own_engine_follows_links_across_sites`, `a_file_that_another_site_keeps_to_itself_is_missing` |
| A page uses up memory or time, or never answers | Limits on every size and number; 1 GiB for a page process and 256 MiB for the network process, checked every 10 ms; a page that does not answer for 5 seconds can be closed, and the browser never waits for one. Some pages still load for minutes or take one tab down (many slow files, thousands of pictures as large as the screen on top of each other, and rules that look at the elements around many others) | `just_below_the_limit_a_page_process_stays_and_just_above_it_is_ended`, `past_256_mib_it_is_ended_whichever_memory_it_is`, `engine/tests/limits.rs`, `request-rules/tests/loader.rs`, `native_own_engine_flood_holds_nothing_up`, `the_browser_ends_requests_that_the_network_process_never_answers`, `native_own_engine_stop_ends_a_page_that_never_shows` |
| A page puts something on the clipboard unasked | Text gets there only as the single answer to the person's own copy, from the tab being looked at, within 2 seconds and at most 8 MiB, without control characters | `text_that_a_page_process_must_not_send_is_never_copied`, `native_own_engine_copies_text` |
| A page poses as the browser, or leads around a refusal | Refusal and stopped pages are the browser's own, with nothing from the page process on them. A link is only a request, judged like a typed address, and the tab goes by the address of the page it shows until the other site answers; a real site cannot open the browser's own pages, and nothing in the system engine by itself. The menus of a page and its links are the browser's own too | `native_own_engine_says_why_a_website_does_not_open`, `native_own_engine_stopped_page_and_reload`, `native_own_engine_follows_links_across_sites`, `native_own_engine_opens_links_beside_and_has_menus` |
| What only tests may do reaches people | The way to our test server is left out when a build is compiled, and a release build with it fails. Packaging refuses programs with the test-only modes | `fetching/tests/shipped.rs`, `the_page_program_with_test_only_modes_says_so_to_the_packaging`, `the_network_program_with_test_only_modes_says_so_to_the_packaging` |
| A library has a flaw or was tampered with | Exact versions with checksums in `Cargo.lock`; each library in the programs has a published review or a record of ours (`docs/library-records.md`), checked by `cargo vet`; known flaws are looked for every day, also in the newest published version | `security.yml`, `validation/test_library_records.py`, `validation/test_published_audit.py` |
| People go on using a version with a known flaw | A public build opens no website in the own engine from 60 days after it was built | `native_own_engine_stops_opening_websites_when_a_public_build_is_old` |

### Risks we accept

The owner agreed to these. The decision records are in `docs/adr/`.

- **A network process that was taken over** sees and can change what every own-engine tab of
  that profile loads. It learns the Windows account name, can read most machine-wide registry
  settings and can send messages to LSASS, Windows' sign-in service. It can also reach private
  addresses that Windows counts as the internet (0008).
- **A server that crashes the network process** interrupts what other own-engine tabs load
  (0008).
- **When nobody says whether a certificate was withdrawn,** it counts as good. Someone with a
  stolen certificate who also blocks that question goes unnoticed (0008).
- **Only the site's own certificate** is looked up among those that were withdrawn, not its
  issuer's. Somebody with the key of an issuer whose certificate was withdrawn goes unnoticed,
  unless Windows itself no longer trusts that issuer (0008, issue #304).
- **In the visitor's own network** addresses are refused only as far as this computer can
  tell: not the router's public IPv4 address, nor devices in another part of a network that
  is divided into several (0010).
- **A page process that was taken over** can send out what it holds, by putting it in the
  address of a picture. It holds one site's page and files, without cookies or sign-ins, but
  some pages can be read only from where the person is (0010).
- **A hostile page can take much memory** for the few milliseconds until it is ended, and
  disturb the whole computer (0011).
- **The memory check cannot see everything.** A page process that was taken over can keep
  shared memory without a handle or a view, which is not counted and comes back only when the
  process ends. When memory then runs low, other pages may be ended first (0011; see "What the
  memory check cannot do" below).
- **The browser's name almost identifies the person,** because so few people use it. Every
  request carries it, with the major and minor version. A site also sees the internet address,
  and a server that several sites use can guess from both what the same person reads (issue
  #186).
- **C and assembly code** does the cryptography. A flaw in it could let a hostile server take
  over the network process (0009).
- **Libraries are not read line by line** by us, and no outside person has to review the own
  engine while it runs no scripts and is off by default. Agents that did not write the code
  attacked it before the opening gate, which is not an independent review by a person
  (0014).
- **When text is copied or searched** in the own engine, a page process that was taken over
  can hand over other text than what is highlighted, and tell its own site the words searched
  for on its page (issue #198).

### How soon a serious flaw is fixed

A flaw is **serious** when it could break one of the promises that the opening gate rests on
(decision record 0014), such as the lockdown, the checks of messages, certificates and
addresses, or one site for each page process, or when it lets someone read or change what is
sent over a secure connection. For a flaw in a library, our code must really use the affected
part.

- We aim to release a fix within **7 days** of its being there.
- If there is none after **30 days**, we aim to release a version without the own engine's
  switch.
- Everything else waits for the next ordinary release.

These are aims, not guarantees. No public version has the switch yet. A daily check looks for
known flaws in the libraries of the newest published version, not only in those of `main`
(`.github/scripts/published_audit.py`). It stays red until a version without the flaw is out,
unless `.github/published-advisories.toml` says why the flaw does not affect that version.

### Shutting the opening gate again

A flaw that breaks one of the gate's promises shuts it: a process that escapes its lockdown or
is taken over, a message that harms the browser, a bad certificate accepted, a forbidden address
contacted, or two sites in one page process. An ordinary crash or hang inside a page process
does not. Shutting comes first, on `main`, before the fix and before the flaw is described in
public:

1. On a new branch from `main`, set `OPENING_GATE_PASSED` in `src/own_place.rs` to `false`.
   No other code has to change: the tests pass either way. The README and the text of the
   switch in Settings (`src/ui/toolbar.html`) then say too much, which can wait for a later
   pull request.
2. Run `cargo test --lib own_place` and, on Windows, the native test
   `native_own_engine_refuses_typed_addresses`. Start a build of it with the own engine
   switched on and open an address there: it has to say "The own engine does not open websites
   yet", and the diagnostics in Settings > System count `refused_gate_shut`.
3. Merge that pull request with the owner's approval as soon as its checks pass. Its
   description says only that the gate is shut, not how the flaw works.
4. Whoever runs a build from source has to update and build again: a build that was made before
   keeps opening websites. Until then the way to stop it is to turn the switch in Settings >
   System off and start the browser again, as own-engine tabs that are open stay open.
   Public releases have no switch so far.
5. Only then fix the flaw, with a test that fails without the fix. A pull request of its own
   opens the gate again, with new evidence for every condition that the flaw or its fix touches,
   and the owner approves it.

Steps 1 and 2 were tried on 2026-12-29 on Windows 11, before the gate was opened: with only the
constant changed the tests passed, and a build started with a saved own-engine tab at a made-up
address refused it, counted `refused_gate_shut`, and had no page or network process running.

## Own engine requests (development builds only)

What fetches real sites for the own engine is two packages. `request-rules/` is the
browser's side and decides; `fetching/` does what it is told, with `ureq` and `rustls`
(`docs/library-records.md`), in the network process described below. They share only plain
values. The rules touch no network: `request_rules::Loader` says for one tab what to ask for
and what to pass on, and `src/own_fetch.rs` in the browser does that for every own-engine
tab. While the opening gate is shut (below) every address is refused before it gets there.
Tests, compiled with `cargo test`, open pages this way only from our own test server, whether
the gate is open or not.

- **What is asked for.** Only `https`, on port 443; `http` is tried as `https`. Refused
  before anything is looked up: a username or password in the address, `localhost` and
  names under it, `.local`, names without a dot, and numbers outside the public internet.
  A page process names a style sheet or picture only by its address and which of the two it
  is, and the same rules judge that; a refused one is missing. Nothing else a page or an
  answer names is asked for: icons, `preconnect`, `dns-prefetch`, `preload`, `prefetch`,
  `ping`, `Link` and `Refresh` headers, frames, scripts, fonts and media (tested with the
  engine reading such a page). What no page process of ours will ask for is reported as
  `Impossible`: any scheme but `https`, or a file before its page is there. That includes
  `http`, which the page process changes to `https` before it asks. The browser's side of a
  page process already ends it for that (see "Messages" below). The
  same is said of a network process that answers a request twice or has contents of an
  answer it never gave, and that one is ended.
- **What `fetching/` contacts.** It looks a name up once and connects to one of the
  addresses that came back, without a second lookup. Only addresses on the public internet
  are used, even when a name has others too (`request-rules/src/public.rs`). Refused are
  private, loopback, link-local, shared, multicast, documentation, benchmarking and other
  reserved ranges, and IPv6 addresses that contain such an IPv4 one (mapped, compatible,
  NAT64, 6to4, Teredo). Refused too is every address in the same network as one of this
  computer's own, which are read again for each lookup: with IPv6 a printer at home has a
  public address like a server's. The first 64 bits are compared, and 24 for IPv4, as how
  large the network is cannot be told there. If the computer's own addresses cannot be read, nothing
  is contacted. Not recognised: the router's public IPv4 address, another part of a divided
  network, a network's own prefix for NAT64, and ISATAP.
- **What certificates name.** Windows' certificate check runs before the server is trusted
  and wants what the certificate names: its issuer's own certificate, and whether it was
  withdrawn. By itself Windows asks there at any host and port, private addresses and this
  computer included, so any server could have this computer send a `GET` of its choice into
  the local network. The network process therefore puts a function of its own in the place of
  the one with which Windows asks, for every kind of address
  (`page-bridge/src/windows/retrieval.rs`), and does not run if it cannot. It asks only over
  `http`, on port 80, at public addresses, judged like any other when a name is looked up,
  follows no redirect, and takes at most 4 MiB within the 5 or 10 seconds Windows allows
  (`fetching/src/certificates.rs`). What it may not or cannot get counts as not there: an
  unknown issuer stays unknown, and a certificate about which nobody answers counts as good.
  So a certificate whose list of withdrawn ones is only at a redirect, another port or
  `https`, or over 4 MiB, counts as good too, where Windows by itself might have got it;
  how often that happens was not measured. A test shows that Windows by itself asks a
  listener on this computer over `http` and `ldap`, and that after this nothing arrives there
  over these or `https`, `ldaps`, `file`, `ftp` and `gopher`. An issuer's certificate that is
  not there is given to Windows as two bytes that are no certificate: told that there is
  nothing, it would not ask there again for some seconds, in any tab, and sites could
  recognise a person by that. The function is a documented part of
  Windows, but few programs use it, so the test runs on every change. On Linux the check
  contacts nobody.
- **What is said.** The rules write the whole request to the server: `Host`, `User-Agent`
  (`RustBrowser/<major>.<minor>`), `Accept`, `Accept-Language`, `Accept-Encoding`,
  `Sec-GPC`, and `Cache-Control` for Reload. No cookies and no referrer. The test server
  checks that nothing else arrives. A proxy in the environment is not used.
- **What a server can connect.** A `Fetcher` keeps its connections for later requests and
  what TLS remembers of them, and by either a server can tell that requests come from the
  same person. So each tab, and each site shown in it, has a `Fetcher` of its own: the rules
  give every request the number of the connections it belongs to (`Connections`), which no
  two tabs share, a new one as soon as the tab's page is on another site, also through a
  redirect, and back again. The network process makes a `Fetcher` for each such number and
  drops it when the browser says so, which it does when a tab leaves a site, moves to a test
  page or closes. The tests check at the server that tabs and sites share neither. A server of pictures that
  two sites use sees two strangers. Both are dropped once unused for 15 seconds, without
  waiting for another request, and when the `Fetcher` goes (`fetching/src/kept.rs`). Not
  hidden: the internet address, which every tab shares, and the same few headers.
- **Certificates.** This computer's own check decides, and neither a page nor a setting
  gets past it. On Linux, whoever starts the browser can replace the system's list of
  trusted issuers with the variables `SSL_CERT_FILE` and `SSL_CERT_DIR`; the network process,
  which exists only on Windows so far, is started without them (tested). Windows also asks whether the certificate was
  withdrawn; when nobody answers, it counts as good. It does not ask that about the issuer's
  certificate. After that check the certificate itself has to list the server: a name among
  its names, a number among its numbers. Windows alone would also take one that only says who
  its owner is, and a number written as a name. A certificate whose check is not over after
  the 30 seconds for an answer counts as a bad one, so its refusal page offers no way to the
  system engine either.
- **Answers that can be read in two ways.** After one with both a length and chunks (any
  `Transfer-Encoding`) the connection is not used again, as somebody in between may have gone
  by the other one. It is closed at once, or after an answer without contents with the next
  request or after 15 seconds. A chunk size written as `+1`, lines that end without a carriage return and a status
  such as 999 are still accepted, as `ureq` does; what is left over after an answer closes its
  connection in any case.
- **What is accepted.** Only `text/html` as a page and `text/css` as a style sheet, packed
  with gzip or not at all, and no part of one (206). A picture is known by its first bytes
  alone (PNG, JPEG or GIF), whatever type is declared, and may not be packed; until they are
  known nothing of it is passed on, and the check is fuzzed every night. A style sheet with
  an error status is missing, while a picture sent with one is shown, as in other browsers.
  A file whose `Cross-Origin-Resource-Policy` keeps it to its own site is missing on any
  other, also when only a redirect to it says so; `same-site` counts as `same-origin`. A
  page process is told the address, the declared encoding and whether the contents are
  packed; the status and all other headers stay with the browser. Contents stay packed:
  only the page process unpacks them.
- **Redirects and retries.** `fetching/` follows none and repeats nothing: it reports, and
  the rules decide. The new address of a page or file is judged like the first one, and its
  name is looked up and judged again. At most 20 are followed, one to `http` as `https`. By
  itself a request is repeated at most twice for one page or file: once when a busy server
  (429 or 503) names a wait of up to 10 seconds, and once when a kept connection ended
  before any answer.
- **Limits.** An answer has to start within 30 seconds, counted from before the name is
  looked up, and then never be silent for 30 seconds. The browser counts too and ends a
  request about which the network process says nothing for 45 seconds (below). Neither an
  answer nor a page as a whole has a limit on its time ("How long a page may load", below).
  After those first 30 seconds the server is contacted no more for that request, though its
  thread lives on until a name lookup or certificate check under way ends. Such a check may
  still ask at further addresses the certificate names, for about 15 seconds in all
  (measured), because Windows does not say for whom it checks. The headers of an
  answer may have 64 KiB, an address 8,192 bytes. As they were sent, a page may have 16 MiB, of
  which the beginning is shown, a style sheet 4 MiB and a picture 16 MiB, or it is missing. All
  of a page together may have 64 MiB, its pictures 56 MiB of them, counted with what arrived of
  files that turned out missing. A page makes at most 1,000 requests, 900 of them for pictures,
  with redirects and repetitions counted, and has at most 256 style sheets. At most 2 requests
  run at once to one server and 8 for one tab. What is over a limit is missing.
- **Files used again.** A tab uses a style sheet or picture again without asking for it,
  as long as it stays on the site and the server's `max-age`, less its `Age`, had not run
  out when the page was opened; never one
  marked `no-store` or `no-cache`, or with `Vary: *` (`request-rules/src/kept.rs`). The browser
  keeps them in memory only, at most 1 MiB for a file and 8 MiB for a tab with what their
  servers said about them, and up to 8 MiB more while files arrive. Going to another
  site forgets them, so that none can tell from the time a file takes what was read before,
  and so does Reload. They count toward the page's limits by size, and style sheets also by
  number, but not as requests. No other tab ever has them.
- **Leaving a page.** As soon as another page is asked for, or the tab goes, the requests of
  the page before end, those that waited are never sent, and nothing said about them reaches
  the new page or counts for it. Ending one closes its connection
  (`fetching/src/cancel.rs`), wakes whoever waits for it and leaves no thread behind, also
  when the server ignores it and stays silent (`fetching/src/tcp.rs`; tested during
  the handshake, before an answer and in its contents). Three things end only by themselves: a
  name lookup, connecting to one address and a certificate check. Nothing more is contacted
  or sent after them, only during such a check (above), and as a file keeps its place among the 8 until it is answered, has
  failed or the page is left, a server cannot pile them up by answering.
- **The test server.** Tests use a server of ours on the same computer, with certificates
  made for each run and trusted by nobody else. The way to it is the feature `test-server`
  of `fetching/`. Without the feature it is not compiled, a release build with it fails,
  and a test fails when any package turns it on for a build. CI also runs the tests that an
  ordinary build refuses the server in a release build. Even with it every rule holds:
  the tests give a public address, which leads to the server. A network process in its
  lockdown cannot reach a server on this computer, and that stays so in tests: a test makes
  named pipes that every container may open and carries what goes through them to the server
  (`page-bridge/src/windows/tunnel.rs`). Only a network program with that feature takes the
  name of such a pipe from its command line, any other ends, and once it has one it finds no
  other server.
- **`unsafe`.** Both packages forbid it. The libraries' records say where they have it.

## Own engine network process (Windows, development builds only)

`fetching/` runs in a network process (`network/`, `rust-browser-network.exe`), one for each
running browser profile (decision record 0008). It is started, locked down, confirmed, watched
and ended by the same code as a page process, described below. It starts with the first
address the rules let a tab ask for and ends when no tab shows or asks for a real site any
more; test pages never start it. What differs:

- **What it may do.** Its new container, deleted before it runs, has exactly four permissions:
  `internetClient`, `registryRead`, `lpacIdentityServices` and
  `lpacEnterprisePolicyChangeNotifications`. The browser reads all four back from the paused
  process, and one missing or one too many means that nothing is asked for: without either
  of the last two Windows would accept withdrawn certificates and say nothing. Tests show that it cannot
  make a window, start a program, make code while it runs, load a library that programs with
  low rights can write, open the person's files or see variables such as
  `HTTPS_PROXY`.
- **The local network.** The lockdown alone does not close all of it. Measured on 2026-12-22
  on Windows 11: Windows refuses it the addresses of the computer's own network if that is
  marked private, and no connection to this computer comes about. But it counts every other
  private address as the internet, such as one behind a second router or a virtual machine's,
  and one of those was reached. In a network marked public, a VPN's, no
  address is refused either. So for those
  addresses it is our own checks that hold, on every connection we make and on what
  certificates name (above). They hold as long as the process does what we wrote. One that was
  taken over by a server could reach such addresses, besides anything on the internet. The
  owner accepted this risk on 2026-12-23 (decision record 0008).
- **Messages.** Requests go to it and answers come back in checked messages with a direction
  and a largest length for each kind (`page-bridge/src/network/`), contents in pieces of at
  most 64 KiB. It may have sent 16 pieces that the browser has not used yet and no more, so a
  fast server fills neither process. An answer to a request that was never made, contents
  before an answer or past its room, a wrong number, or text that is not what it says ends
  it. What it says is fuzzed every night together with the rules that take it.
- **When it is ended.** Over 256 MiB of its own and shared memory, after 5 seconds without an
  answer to "are you still there?", on an impossible message, or when it crashes. A slow
  website is not a hang: every request has a thread of its own. All requests under way fail,
  none is made again by itself, and the next one starts a new process in a new container. A
  page that was still loading shows what it has and asks for nothing more, so a page whose
  requests end the process cannot start it again and again; pages that had loaded stay. When
  Windows runs low on memory it is not among those that are ended to make room. A waiting
  request takes at most about 1 MiB (measured), and a tab makes 8 at once. Someone who can
  change unencrypted traffic could still end it with about 15 large lists of withdrawn
  certificates at once; loads then fail and nothing else happens.
- **Requests it never answers.** It has 30 seconds of its own for a server that is silent. If
  it does not keep to them, but goes on answering "are you still there?", the browser ends the
  request: after 45 seconds in which it says nothing about that one, as if the server had been
  silent. Other requests go on. Time in which the browser did not look, or had no room for more
  of the answer, does not count. This also ends the request of a server that sends so slowly
  that no part of its answer can be decrypted for 45 seconds, below about 360 bytes a second
  for the largest TLS records. A process that was taken over can still keep a request open by
  passing on a byte now and then, as a server can ("How long a page may load", below).
- **Withdrawn certificates.** A test that visits servers kept for this purpose, each with a
  certificate its issuer withdrew, shows that the real process refuses them. It runs every
  night in a standard AppContainer and before a release in the full lockdown (owner
  checklist). `example.com` has to be accepted beside them.
- **What is given to people.** The Windows packages contain the program, though public
  releases have no own-engine tabs that could start it. Its cryptography is assembled from source with a pinned NASM
  (`packaging/windows/install-nasm.ps1`), and packaging refuses one with the test-only modes.
- **VPN.** With NordVPN connected (NordLynx, 2026-12-22) it reached real sites through the VPN
  and refused withdrawn certificates as before.
- **Not tested.** Other VPNs, Windows 10, computers managed by a company, and whether Windows'
  own download of issuers it does not know yet still works through our function.

## Own engine page process (Windows, development builds only)

The own engine (`engine/`) draws pages only inside a page process: the page
program `rust-browser-page.exe` (`page/`), one per tab. Every way to an own-engine tab (the
Menu item, the right-click menus of pages, links and tabs, links opened beside a page, and
saved tabs) is there only while Settings > System > Own engine (experimental) is on. That switch is off by default, never offered in private
windows, and compiled out of public releases (`RUST_BROWSER_PUBLIC_RELEASE` in
the release workflow; `src/test_pages.rs`). An own-engine tab opens the test
pages built into the browser (`engine/pages/`, addresses `rust-browser:test/<name>`) and,
since the opening gate was passed (decision record 0014, issue #221), websites. One constant,
`OPENING_GATE_PASSED` in `src/own_place.rs`, opens and shuts that gate. An address that is
refused, for whatever reason and also while the gate is shut, gives a refusal page of the
browser's own; with the gate shut that is before anything is looked up or requested, and
without a page process or network process. `native_own_engine_refuses_typed_addresses` checks
that a server at the typed address then gets no connection. Only a press on that page's button
opens the address, in a new tab with the system engine; the toolbar page sends no address with
it, because the browser knows the one it refused. The toolbar page cannot ask for a refusal
page. In tests the gate is always shut until a tab was given the test server, by code that is
compiled only into tests, so no own-engine tab in a test opens a real site. A saved own-engine tab must name a
shipped page or a website's address, without a username or password; anything else makes the
saved session invalid. With the switch off they are dropped at start, and with it on each goes
through every check again. They are saved apart from the other tabs' addresses, so that no version
opens one in the system engine unasked. Of a website the own engine shows, only its address and
title are written to disk, in the browser history and the session;
`native_own_engine_remembers_only_history_and_session` looks through the whole profile folder
for more, and again after Clear browsing data.

More rules in `src/own_place.rs` are asked
each time an address is opened, Try again included, before anything is looked up:

- **Expiry.** `RUST_BROWSER_PUBLIC_RELEASE` holds the time of the build, so a public build
  cannot lack one; anything but a time in seconds fails the build. From 60 days after it, by
  the PC's clock, no website opens in the own engine, and none while the clock is set to
  before the build. Somebody who keeps setting the clock back can get around it, on their
  own PC only. A page already open stays, with its files still loading. The Linux packages
  have no own engine and no such time.
- **Windows version.** No website opens before Windows 11 (build 22000), or when Windows
  does not tell its version, also in builds from source. The attack tests passed there and
  on nothing older. Later versions, Windows Server 2025 among them, pass this rule without a
  test of their own, because the lockdown is confirmed at every start.
- **Proxy.** No website opens while Windows is set to use a proxy or a proxy script
  (`src/native_proxy.rs`, read again for each page), because the own engine connects
  directly and could bypass what the person relies on; nor when Windows does not say. With
  only "Automatically detect settings" on, it connects directly. A proxy set while a page
  loads counts from the next page on.
- **Memory reading.** No website opens where Windows does not tell all the memory a page
  process uses, because the hard limit would not hold there.

Every website address that is not opened gives a refusal page with a reason of its own
(`Refusal` in `src/own_place.rs`, which also lists the buttons of each). The browser writes
all of it; a site decides only which reason it is and, if it forwarded, the address shown as
text, without a username or password. "Open in system engine" is in the site panel, the tab
menu and the prompt for a page that hangs too, but on a refusal page only where that page
offers it, so one for a bad certificate leads nowhere else. The menu of a page or a
link can open its address in the system engine too, before the own engine has asked that
site for anything; the system engine then checks the certificate itself. That menu closes as soon as
a refusal page shows. A site that cannot be reached, also
because of a VPN, is never asked again with less protection. The diagnostics count reasons,
never addresses.

How each page process is kept apart and held to its limits:

- **Lockdown.** `page-bridge/src/windows.rs` starts the page program in an AppContainer of its
  own (see below) with no capabilities and, in the browser, as LPAC
  (without the "all application packages" group); low integrity; a filtered token
  without administrator rights or privileges; Win32k system calls disabled; no
  child processes; no code made while it runs; no libraries from other computers or from
  files that programs with low rights can write (those with a low integrity label); none of
  the old ways for other programs to add code to it (Windows calls them extension points);
  a job that ends it with the browser's last handle; no standard
  handles; an environment of only `LOCALAPPDATA` and `SystemRoot`. All but the last two are
  read back from the suspended process before it runs: container and capabilities, LPAC (by
  Windows' own answer to whether it may open what every container may), integrity, rights
  and privileges, Win32k, child processes, code, libraries and extension points, and the job
  with its limits. Tests also try to make code and to load such a low library; a library from
  another computer and the extension points are only read back. Security software that puts
  code of its own into every process was not tried: it could keep both programs from
  working, and then pages do not open. The process then opens a
  file only LPAC refuses (one a standard AppContainer could read), and the browser
  sends it nothing unless that open failed with "access denied". Any step that
  fails means the page does not open; there is no weaker fallback and no setting.
  CI machines check a standard AppContainer; LPAC is owner checklist item 48.
- **A container of its own.** Every start of a page process makes a new AppContainer
  (`page-bridge/src/windows/container.rs`) named `RustBrowser.Page.` and 128 random
  bits, never used again; a name that exists already is refused. While the process is
  still paused, the browser reads back that it is in exactly that container, deletes
  the container's folder and registry entries, and checks that both are gone. If any
  of this fails, the page does not open. Another program that has the folder open is
  waited for up to 250 ms. So page processes share nothing: tests check that one cannot
  open another, find its named memory, write a file or a registry key, or read the
  page program. A browser that crashes between making and deleting a container leaves
  it behind; the next browser that opens an own-engine tab deletes it, whether its
  folder, its registry entries or both are left. It touches only
  names of this pattern that no living browser is at work on (each holds a named mutex
  meanwhile), so several profiles, private windows and tests can run at once. One that
  cannot be deleted yet is tried again at each start and keeps no other page closed:
  nothing ever runs in it again. The browser removes the folder itself before it calls
  Windows, because Windows' own function follows a junction in the folder's place; a
  junction there or inside is removed, never followed. A program already running as the
  same person could still put one there between the two steps, and could delete the same
  files itself.
- **One site only.** A page process holds pages of one exact origin, or test pages. The
  address after all redirects decides: the same site keeps the page process, another gets a
  new one, and so do Reload and a move between a test page and a real site. The browser knows
  the site itself; nothing a page process says changes it. No real site opens
  when the memory check (below) does not see all memory Windows counts.
- **Nothing from disk or the network.** The page program runs from a copy in a
  folder of the browser's own in `%ProgramData%`, which only the person, administrators and
  the system may use. Folders left by a browser that crashed are deleted at the next start.
  A page process's container may read that copy only while the process is started, not once
  it runs. It receives the page and the style sheets and picture files it asks for in
  messages, in pieces of at most 64 KiB, and the fonts as memory it can read but not change.
- **No name of the person.** The Windows account's name is in the path of the person's
  folder, so a page process gets no such path: its program does not run from there, its
  environment holds only the Windows folder, and before it runs the browser erases the paths
  to the person's folder and to the browser's own program that Windows leaves in its memory
  (`page-bridge/src/windows/traces.rs`), or the page does not open. A test looks through
  all memory of a running page process, and asks Windows for the name in five ways, which
  LPAC refuses. Not covered: in the ordinary AppContainer that CI uses, Windows tells the name;
  the page program itself holds paths of the computer it was built on, which in a build of
  one's own can name the person; and a page process can learn the number (SID) of the
  account. Only tried on Windows 11, and not with security software that puts code of its
  own into every process. The network process gets no such path either, but may ask Windows for the name.
- **Messages.** Our own format (`page-bridge/src/message.rs`): a fixed list of
  kinds, each with a direction and a largest length checked before anything is
  read, a process number, numbered in order, UTF-8 text checked. Nothing the page
  process sends carries a handle, a file name or a memory size: pictures go into
  memory the browser made, at the size it chose. A message that fails any check,
  or that no correct page process could send at that point
  (`page-bridge/src/session.rs`), ends the process at once. What a page process says is
  fuzzed every night.
- **Files a page asks for.** A request is a number, one of two purposes (style sheet or
  picture) and an address. A page process is ended when the number is not the next one,
  before it was sent any page, when there is no page any more, when the page was left for another (also after going back to it), after 4,096 files, or when
  the address is anything but a normal `https` one without a fragment; only the browser's own test pages may
  also name files of the browser (`rust-browser:`). For a test page only the files built into
  the browser are handed over, and everything else is missing. For a page of a real site the
  rules above decide, and a page process that asks for what they call `Impossible` is ended.
  Either way it is told only that a file is missing, not why. A page that was complete may
  ask for more, because its style sheets can name other pictures for another size of the
  window; these count toward the same limits of the page. A site can therefore tell from
  such a request that the window was resized or zoomed, as in other browsers. It is also ended when it calls a page complete that is not, or sends a
  followed link of a page it has not called ready, or such a picture without a page before that
  it can be of. Until it says that the
  latest page is open, whatever it asks for belongs to the page before and is
  ignored.
- **The page before.** Until a new page can be shown, the page before stays in view: in the
  same page process if that holds both, else in its own, which is told that nothing more
  comes, gets no input and ends with the new page's first picture. Each of the two processes
  has its own limits. The tab goes by the new address meanwhile, so the browser paints the
  page before again only for a new size of the page area, whatever its process sends. Only
  the browser decides which page may come back: a page process may say that a page has no text
  only once it was sent all of a page that it was asked to stop, or that broke off as it was
  told or said itself (it unpacks the contents), and that it gave the page
  before up only while it holds one, or as the browser takes that one back, when the two
  messages cross and the process, left without a page, is ended; either at any other time ends it. A page process that was
  taken over can call a page with text empty, which only leads back to the page before, with
  that one's address, or to the browser's page that says the connection broke off.
- **Pictures.** Each size has a number; a picture for an earlier size is ignored.
  The browser copies each picture out of the shared memory and paints only its
  copy, so the page process cannot change pixels while they are shown. A page
  process that keeps writing after handing a picture over can only spoil its own
  picture. When its tab is hidden, the browser frees its copy and the shared memory
  and tells the page process to do the same; a picture that still arrives is ignored.
- **Picture files.** The browser hands over the bytes of the PNG, JPEG and GIF files a
  page asks for and never decodes them itself: only the page process does, behind its
  lockdown. It reads the headers of all pictures first and checks the size each claims
  (16,384 a side, 64 megapixels). Only pictures near the screen are kept decoded, 256 MiB
  for all of them at once. They are decoded one at a time, and only if the memory worked out from the header fits beside
  the page's boxes and text, which come first: a picture never ends the page or cuts its
  text, and neither do the words that stand for one. While a page loads, up to 512
  MiB of pixels are decoded to find the damaged ones; any others are only found when they
  are about to be seen, and leave their space empty. What all scans of a JPEG
  file go through together has a limit, counted before it is decoded: the worst file within it
  took 3.6 seconds in one step, so a slow computer can still show that the page does not
  answer. One drawing reads and makes at most 256 million pixels to scale pictures; past that
  they are scaled in the cheapest way. How long decoding takes also decides how many pictures
  one drawing decodes. Compressed text and colour profiles are skipped. A file that a decoder refuses, or
  panics on, shows as missing; the panic is caught there and the page goes on.
- **Pictures written into an address (`data:`).** The page process reads these itself, and
  the browser never sees them. They are pictures only: a `data:` style sheet is missing and
  a `data:` link leads nowhere. What they hold is judged by its first bytes, like a file,
  and counts toward the same limits. There is no limit for the address alone, or for
  how many there are, as the page or style sheet they are in has one.
- **Text.** The page process also unpacks gzip and decodes all text, whatever the encoding,
  for pages and style sheets; the browser hands over the bytes as the server sent them, with
  the encoding it named. A small packed file can become a thousand times as large, so
  unpacking stops at 16 MiB for a page, which then shows its beginning, at 4 MiB for a style
  sheet and at 32 MiB for a page and its style sheets together. Each counts once however often
  the page uses it, or once for each encoding that its uses give it. A style sheet past a limit, damaged or cut off is missing. One stays packed
  until the page uses it. Both readers are fuzzed every night.
- **Stopped page.** A page process that ends by itself, sends a message that
  fails a check, cannot be locked down, or whose engine stopped the page (broken
  structure; the browser then ends the process) leaves the tab on a stopped page
  in the browser's own toolbar page, where the new-tab page is: its own heading,
  one sentence for the cause, the address the browser opened and a Try again
  button; the page area is hidden and holds no picture. Nothing on it comes from
  the page or the page process (not even the reason a message was refused), and
  only a code goes to the local diagnostics record. The toolbar page cannot ask for
  a stopped page. Try again, which is Reload, or going back or forward from
  there, starts a new page process under the full lockdown, with its own process number; nothing restarts by itself and
  nothing falls back to the system engine or a weaker lockdown.
- **Hangs.** A page process never makes the browser wait: its pipes are read and
  written on threads of their own. Once a second the browser asks it "are you
  still there?" (at most one question unanswered; an answer to any other question
  ends it as a bad message). If it has not started, answered or sent a picture it
  owes within 5 seconds, its last picture is dimmed and the toolbar asks
  "This page isn't responding" with Wait (another 5 seconds; closing the prompt
  also waits) and Close page, which ends it and shows the stopped page for a hang. A page
  owes a picture only once it says it can be shown: loading is cut into short pieces of
  work, between which the page process answers, so a large page or one that waits for a file
  is not taken for a hang.
  Time in which the browser itself was busy does not count, because the answer may wait.
- **How long a page may load.** Loading as a whole has no limit of its own (decided for issue
  #297). A site that is slow but goes on sending would otherwise be cut off (only one far slower
  than any usual connection is, see "Requests it never answers" above), and a page shows
  what it has before all of it is there: it waits for its style sheets only until 3 seconds
  after the site's answer. What a page can take is limited in
  other ways: each request by silence, all of them by number and size, both processes by
  memory. So a site that sends a little at a time can keep its tab loading for as long as it
  likes. That costs up to 8 connections and what the process does with the pieces, and the
  person can end it at any time with Stop, another address, Reload or closing the tab.
- **Stop always ends loading.** It ends the requests at once, and the page shows what has
  arrived. Counted from the first press, the page process has 5 seconds for that, also if it
  answers every "are you still there?". After that a tab that still loads
  stops loading: a page that shows stays as it is, and one that shows nothing is given up. The
  page before then comes back if there is one. Otherwise the tab is without a page until
  Reload or another address. The page process of the page that was given up ends, unless it
  also holds the page before, on the same site: ending it would lose that one too. It then
  has to draw that page, or counts as hung after 5 seconds. A very large page that a
  correct page process cannot show within that time is given up as well. Time in which the
  browser itself was busy does not count here either.
- **Floods.** A page process that sends without end fills no memory of the browser and
  keeps it from nothing else (`page-bridge/src/conversation.rs`). At most 256 of its
  messages wait in the browser, about 2 MiB of the longest ones; then its pipe fills up
  and it has to wait. One look handles 64 messages and copies one picture. However much
  arrives, it puts one event in the browser's queue until the browser looks, beside one a
  second from a clock, and after a look the browser first does everything else that waits,
  such as mouse, keyboard and timers, which Windows would otherwise hold back for as long
  as the flood lasts. On Windows, however often titles change, in tabs of either engine,
  each window's toolbar and title bar are told of them at most 4 times at once and then 4
  times a second, and the session is saved for titles alone at most once in 5 seconds and
  when the browser closes; the last title is always passed on (`src/title_pace.rs`),
  unless the browser is killed before its turn. What else a page process can change in the
  toolbar has no such limit: whether its page was cut short, and the number of matches
  while the find bar is open. The message that gives picture memory back waits only once,
  so a page process that sends pictures and reads nothing fills no memory either. The hang
  check, the memory limit, closing the tab and other tabs go on working, which tests show
  with the real page program. The network process has the same limits in numbers of
  messages; its longest ones are 64 KiB, so about 16 MiB of them can wait.
- **A process that does not read.** What the browser sends waits until the process reads it
  (`page-bridge/src/outgoing.rs`). A server decides how small the pieces of a page are, so
  those that wait are joined to up to 64 KiB, and what is left of a page is dropped when
  another is opened. At most about 96 MiB may wait for one process, counted with what each message
  takes beside its contents. The rules pass on at most 64 MiB for a page, so only a process
  that does not read gets there, and it is ended as one that stopped answering, also if it goes on
  answering "are you still there?".
- **Memory.** The page process's job refuses it more than 1 GiB of its own memory;
  its allocator then ends it with an exit code of its own, which only picks the
  "over 1 GiB" sentence instead of "crashed". The job does not count shared memory
  the process makes itself, so a thread of the browser that does nothing else
  (`page-bridge/src/windows/memory.rs`) reads the process's own and shared memory
  (`SharedCommitUsage`) every 10 ms and ends one over 1 GiB itself, however busy the
  rest of the browser is. A process is watched from before its first instruction until
  it has ended, by a handle that stays open meanwhile. If the thread cannot run ahead
  of other threads, no page process starts; should it fail, every page process it was
  given ends.
- **What the memory check cannot do.** It takes time. A page process told to take
  1.1 GiB of shared memory at once, without writing to it, was gone after 4 to 10 ms
  (medians of three runs of 40) and after 74 ms at the longest, on a busy Windows 11 PC;
  ending one that has written 1 GiB takes longer. Until then a page that has taken over
  its page process can take the computer's free memory. Decision record 0011 accepts
  that, with these figures. And the check ends processes over the limit of *counted*
  memory only. Windows counts shared memory for a process while the process has a
  handle or a view of it. A page
  that runs its own machine code can close both and keep the memory alive with a thread
  that waits for it: such a process held 280 MiB at a reading of 6 MiB, and its job did
  not stop it either. It cannot use that memory again, but the computer gets it back
  only when the process ends. Kernel objects such as events are not counted either.
- **Low memory.** The same thread asks Windows' event for low commit
  (`HighCommitCondition`). While it is set, the thread ends the page process that uses
  the most, hidden ones before shown ones, one a second at most. The tab shows the
  stopped page with a sentence for this cause. The order comes from the same reading,
  so a page process that holds memory it is not counted for can outlast innocent pages,
  which are ended before it.
- **Missing memory readings.** Windows versions from before September 2023 leave
  shared memory out of the reading without saying so, and a reading can fail.
  `Launcher::memory_reading` tries one on shared memory of the browser's own each time
  it is asked, looks whether every page process could be read in the last round, and
  tells the two cases apart. With either, test pages still open; real sites do not.
- **Pages that are too large.** The engine stops reading at 2 million nodes, of which
  attributes count as more, stops making boxes and text at about 850 MiB of estimated
  memory, styles and the tracks of grids included, leaves out style rules past 300 MiB of
  their own and lines of text past 500,000
  (fewer if many inline boxes go on over them), and stops a picture at 1 million drawing steps.
  Pages made to have as much as possible of one thing took at most 834 MiB of the 1 GiB in a
  real page process (2026-12-27), and tests hold several of them below 900. The page then shows what it has and the browser's own notice bar says
  so, in the browser's words; the page process sends only a code.
- **What is missing from a page.** The page process says that a style sheet named at the
  page's top is missing, damaged or too large, by the number it asked for it with. A number
  it never asked for, or one whose file is still coming, ends it, unless the browser went on
  to another page and back, when the two may have crossed. Why a file was not loaded
  stays in the browser. A page process that was taken over could at most show or keep back
  one of the notices, or the refusal page for a connection that broke off, whose texts and buttons are the browser's; **Open in system engine**
  opens the address the browser itself knows for the tab, and over a refusal or stopped page
  only if that page offers it.
- **Pages that forward by themselves.** `<meta http-equiv="refresh">` and the `Refresh` header
  are never followed: nothing is asked for until the person presses **Go to** beside the
  notice. The page process sends the address of the first, once for each page and only while
  that is read (anything more ends it); the header's is read by the browser's own rules and
  kept from the page process. Either is no more than a link: `Place::linked` judges it when
  the notice is made and again when the button is pressed, and it is then opened like one,
  under every rule above. The toolbar sends no address with the button. The notice names the
  host as the browser reads it, or within the same host the address, never a username or
  password. A page process that was taken over could name another address, as it could with
  any link.
- **Misbehaving mode (tests only).** The page program can crash, send text that is
  not UTF-8, a picture for a size never set or a message out of order, ask for a file on the
  computer, report a
  broken structure, stop answering, never say that a page can be shown or is complete, or take as much memory of its own or shared memory
  as a test asks for, so tests can check each case. Tests can also report low memory or
  an older Windows to the memory check without either being true. Native tests make a page process stop
  answering by suspending its threads, also only in test builds. It can also try
  attacks a test names on other page processes, files and the registry, and tests can
  make each step of the container fail. It is behind the `misbehave`
  feature of `rust-browser-page` and `page-bridge`, which only dev-dependencies
  turn on; the release workflow builds the page program without it, packaging refuses
  a page program built with it, and a page
  program built without it refuses the extra command-line argument and ends.
- **Page area.** The browser shows its copy of each picture in a child window of
  its own (`src/page_area.rs`), placed and stacked like a website's view. The page
  process never receives that window or any other handle.
- **Links.** A followed link is only a request: the page process sends an address,
  and the browser alone decides where it leads (`Place::linked` in `src/own_place.rs`). A link to a
  part of the page shown is an entry in the tab's list, and the browser tells the page process to go
  there with a numbered message; nothing is asked for. It is one only if the rest of the
  address is that of the page the browser shows. Any other
  `https` or `http` address without a username or password is opened like a typed one, under every rule
  above, and gives a refusal page where one forbids it. Only a test page leads to test
  pages: a real site can open none of the browser's own pages, by a link or a redirect. Anything
  else is refused with a notice, and nothing is ever handed to the system engine unless the
  person chooses that in a menu. With the address the page process says whether the link opens in the same tab,
  in front of it or behind it; a wrong answer only puts the same page, under the same rules, in another tab. A page
  process may send one link for each click the browser sent it; one more ends it
  as a bad message. Only the latest click counts, for one link, for 5 seconds and while its
  tab is shown; any other link leads nowhere, also one of a page that was only slow. Clicks
  that open a link behind the page (with Ctrl or the middle button) count apart from the
  others: each is good for one such link, so that several can be opened quickly, and for nothing
  else. A page whose tab is no longer selected opens no tab. Until the site a link leads to has answered, the tab keeps the address
  of the page it still shows, in the address field, the session and everywhere else, because
  that page chose the other one and may look like it; Reload, Back and Forward start from it too. For a typed address, Back
  and Forward the new address shows at once, and the page before takes no more input and draws
  again only when the page area changes its size. After a link or Reload it takes input until the
  site answers, and a link followed then replaces the one that is waited for. The browser keeps the tab's back/forward list and numbers each
  page it sends; until the page process says that page is open, whatever it sends
  is about the page before and is ignored.
- **Menus.** The menu of a page or a link is drawn by the toolbar page, never by the page
  process. For a right-click the browser asks the page process, in a numbered question, which
  link is at that point, and gets an address or none. The answer counts only for the latest
  question, for 5 seconds, and not once the person has clicked, pressed a key or opened a menu with
  the keyboard, the tab is hidden or another page opens; one that was never asked for ends the process. The browser keeps the
  address with the tab it is about, and the toolbar page learns only which items to offer
  (`PageMenu` in `src/own_place.rs`) and sends back only which was chosen. Once the tab goes by another page, or shows a refusal page or stopped page,
  the menu closes and none of its items does anything. A false address
  therefore gives no more than a link to it on the page would: a new tab opens it under every rule above, the
  system engine opens only websites, and what is copied is a whole address without a
  username or password.
- **Copying.** A page process cannot reach the clipboard, and nothing it sends gets there by
  itself. When the person presses Ctrl+C or chooses Copy, the browser asks for the marked text in a
  numbered question and takes one answer to the latest one, within 2 seconds, in pieces of at most
  8 KiB and 8 MiB together, and only while that tab is selected and the person is still in the window they
  copied in, so that a page cannot replace what they copy elsewhere meanwhile. Time in which the browser itself was
  too busy to look is not counted. Hiding the tab or opening another page
  ends the question, and so does asking again while the page does not answer. An answer that comes late or to an older question is dropped; one that nobody asked for,
  a second one, one over the limit or one that is not UTF-8 ends the process. The browser removes control characters
  but tabs and line feeds, and writes plain text only. When nothing comes or the text is too long, a notice says so
  and the clipboard keeps what it had. What the text says is still the page's: it can differ
  from what the page shows, as with any copied text. Page processes with a test-only mode try each of
  these (`text_that_a_page_process_must_not_send_is_never_copied`).
- **Finding.** The words in the find bar go to the page process of the page being searched and to
  no other, only while the bar is open, and are never written to disk, to the session or the
  diagnostics; the tab keeps the last ones in memory. The bar closes before a page that was typed or
  gone back to is asked for, and before any other opens, so no page gets words that were meant
  for the one before. The page process answers each numbered question with three numbers: which match
  is the current one, how many there are (at most 1,000), and whether there are more. The browser writes "Searching…" and "in the part
  shown" from what it knows itself, so a false answer gives a wrong count and nothing else. An answer
  to no question, or with numbers that cannot be, ends the process. When the bar opens the browser also asks
  for the marked text, once, and takes at most 200 bytes without control characters; the toolbar page only ever puts
  them into its text field. That text is the page's choice, and it is searched for in the same page.
- **Input.** The page area has the keyboard while its tab is in use. Each key is
  offered to the browser's shortcuts first; those never reach the page. The page
  process gets only what is done in its own page area: keys, typed text (at most
  4,096 bytes of UTF-8), pointer positions, clicks (how many in a row, up to three, and
  whether Shift or Ctrl is held) and those of the middle button, where a menu was asked for, wheel turns (after where the pointer was then) and whether the area has the
  keyboard, each in a checked message. While the main button is held down it also gets
  positions outside its area, as text is marked past the edge and scrollbars are dragged
  there, at the pace of a timer; they stop when the button
  comes up, another window takes the pointer or the tab is hidden. Which text is marked
  stays in the page process until the person copies it: the browser is only sent the picture. Nothing is sent before its lockdown is
  confirmed. Pointer moves and wheel turns are merged until the last ones were
  answered, and once the page counts as hung only a change of focus is still sent,
  so little waits for a page that does not answer. What comes back is the
  scroll position (two finite numbers, neither negative, with the number of the last jump to a part
  of the page that it knew, so that one from before a jump is ignored) and the background colour sent with
  each picture; an answer to input that was never sent ends the process.
- **`unsafe`.** The engine forbids it and the page program forbids it. It is in
  `page-bridge/src/windows.rs` with its folder, and in the page area window (`src/page_area.rs`:
  registering, placing and painting it, and reading its input), each block with the reason it is sound
  (Clippy's `undocumented_unsafe_blocks` is an error in `page-bridge`).
- **Known limits.** The staged copy of a browser that crashed stays in the temporary
  folder. The empty container `RustBrowser.PageProcess`, which every page process
  shared before, stays on computers that ran an earlier version. Containers were
  measured on Windows 11 only.

## Extension popups and fullscreen (after v0.21.0)

- **Extension popups.** Clicking the shield opens the extension's own toolbar page
  (`action.default_popup` or `browser_action.default_popup`) in a small view of the
  normal website profile, as other browsers do. The page is the extension's code with
  the extension's own rights; Rust Browser adds no rights to it. The path is read from
  the manifest the user added and accepted only as a plain relative `.html` path (no
  scheme, query, fragment, `..` or leading slash). The view may navigate only within
  `chrome-extension://<that id>/`, has no DevTools, downloads, permissions, clipboard
  or browser accelerators, and cannot open windows: an HTTP(S) address it asks to open
  becomes a new tab like any link; anything else is dropped. Its only message to the
  browser is its size (`size:<w>,<h>`, clamped to 25-800 by 25-600). It never opens
  in private windows.
- **The tab it acts on.** WebView2 treats every view as its own tab and window, so a
  script added before the popup's own replaces `chrome.tabs.query({active: true,
  currentWindow: true})` inside the popup with the tab showing the current page,
  matched by address and, for duplicates, by `performance.timeOrigin` read through the
  extension's own `chrome.scripting` (its own host access applies). An extension
  without access to the page sees no tab, as without `activeTab` in other browsers.
  Nothing else in the extension changes.
- **Fullscreen hides the toolbar.** HTML fullscreen now shows the page alone, as
  other browsers do, so the origin indicator is hidden while it lasts. To keep a page
  from passing itself off as the browser, every entry into fullscreen (including
  switching to a tab that is in fullscreen) names the page's host for four seconds
  in a notice drawn by the trusted toolbar view, clipped to the notice and raised
  above the page: "<host> is now full screen - Press Esc to exit". The host comes
  from the parsed page address, never from page content. Escape always reaches the
  page and leaves fullscreen; a dropdown or panel brings the toolbar back.

## v0.21 shield, side columns and new-tab tiles

- **Shield count.** While at least one extension is added, each content view in a
  normal window turns on WebView2's DevTools `Network` domain for itself only, with no
  response, resource or upload buffering (`maxTotalBufferSize`, `maxResourceBufferSize`
  and `maxPostDataSize` are 0). Two events are read: a failure with
  `net::ERR_BLOCKED_BY_CLIENT`, and a redirect from a website address into
  `chrome-extension://`. Addresses are compared and dropped; only a count per page is
  kept, in memory, and nothing is logged. No DevTools client is exposed to pages or
  to the toolbar. Turning off Settings > Extensions > Count blocked
  requests, or removing the last extension, removes the three event handlers from
  every page and turns the domain off. Private windows never turn it on. The measured cost is in VALIDATION.md.
- **What the shield claims.** Whether an extension "can block requests" comes from its
  manifest permissions (`declarativeNetRequest`, `declarativeNetRequestWithHostAccess`,
  `webRequestBlocking`), read from the folder the user chose (at most 1 MiB); asking
  for a permission is not proof that it blocks ads, and the panel does not say it is.
- **Side columns.** The tab column and the library column are trusted views built
  exactly like the toolbar: the same local document (the role is a URL fragment), the
  toolbar's separate profile and engine process, password saving and autofill off, no
  extensions, navigation limited to that exact document, the same content security
  policy and the same command bridge. They never overlap the page or the toolbar. A
  failed column is rebuilt at most three times in two minutes, then the window falls
  back to the tab strip or closes the library. A test checks the profile, engine,
  form settings, refused navigation and recovery.
- **Private windows and vertical tabs.** A private window reads one value from the
  normal profile's session file when it opens, read-only: whether tabs go down the
  side. Nothing else is read (favourites, history, theme and the rest stay default),
  the switch is refused in a private window, and private windows never write the
  normal session; a test compares the file byte for byte.
- **Favourite icons.** A favourite keeps its site's icon as a `data:image/png;base64`
  URL of at most 8 KiB, taken from the same checked PNG bytes as tab icons. It is
  checked when saved, when settings load (a bad one makes the settings invalid like
  any other bad favourite) and again by the page before it is shown. No icon is ever
  fetched by the toolbar. New-tab backgrounds are CSS drawn from the theme tokens; no
  image is stored or downloaded.

## v0.21 profiles

- Each profile is a separate process with its own folder, session lock, WebView2
  environments and hand-off endpoint; no cookies, storage, passwords, extensions or
  library data are shared. Private windows of a profile stay temporary (see the
  private windows paragraph below for what changed on Windows in v0.23).
- Profile ids name folders, so only `default` and `p<n>` (1 to 6 digits, no leading
  zero) are accepted, from the command line (`--profile=<id>`, one token, never from
  a link), from the toolbar and from the list file. Names are bounded text and are
  only ever set as text in the toolbar and picker; the picker's data is JSON with
  `<` escaped.
- `profiles.json` is size-limited and validated on read; a damaged list is never
  replaced, and the Default profile still opens. Changes are atomic under a lock.
- Deleting a profile needs a confirmation in the toolbar, is refused for Default,
  for the window's own profile and while the profile is open (its session lock),
  and only ever removes `profiles/<id>` for a validated id.

## v0.21 dropdowns over the page

- Dropdowns no longer capture the page. While one is open over a webpage, the trusted
  toolbar view is raised above the page and clipped to the chrome and the dropdown;
  the page stays a separate, unprivileged view and only receives input outside that
  clip. The dropdown's position comes from the toolbar document, and the browser
  ignores it unless a dropdown is open and every value is finite and positive.
  (Earlier v0.21 builds showed an in-memory JPEG still of the page instead.)

## v0.20 extensions, layout and the first release

### Browser extensions

- **Extensions run with broad access.** An extension the user adds can read and
  change every page it matches in normal windows, including form contents and
  passwords as they are typed, make network requests and keep its own storage.
  Rust Browser does not restrict or review what an extension does; WebView2 enforces
  the permissions in the extension's manifest. Users should add only extensions they
  trust, from the extension's official release.
- **Website profiles have extensions; the toolbar never does.** WebView2's extension
  support is on for website views. Since v0.23 (owner decision, 2026-11-26) private
  windows run extensions too: each private window adds the built-in uBlock Origin
  and the extensions the user added and left on in a normal window, from their
  folders, each time it opens. Private windows still refuse every extension command
  (add, remove, turn on or off, the built-in blocker's switch) and ignore a folder
  chosen there. The toolbar has its own profile, never has extension support turned
  on and never runs extensions (tested: the toolbar profile lists only WebView2's two
  built-in Microsoft extensions).
- **One extension is bundled; none is downloaded.** The built-in ad blocker is the
  official uBlock Origin 1.77.2 Chromium release (GPL-3.0), embedded in the program
  unchanged; `the_embedded_zip_is_the_pinned_release` checks it against the SHA-256
  GitHub publishes. On first start it is unpacked into the profile's
  `built-in\ublock-origin` folder by Rust Browser's own ZIP reader (`bundled`), which
  accepts only stored or deflated files with plain relative names (no absolute paths,
  `..`, backslashes, drive letters or NUL), at most 5,000 files and 128 MiB in all,
  writes into a new folder and swaps it in only when complete
  (`unsafe_or_damaged_archives_are_refused`,
  `the_release_is_unpacked_once_and_replaced_when_it_changes`). uBlock Origin then
  downloads filter-list updates itself, as it does in any browser. Otherwise Rust
  Browser never downloads, updates or installs an extension on its own: the user picks
  an unpacked folder in a Windows folder dialog; the browser checks that it holds a
  valid `manifest.json` (version 2 or 3, at most 1 MiB) and passes the folder to
  WebView2's `AddBrowserExtension`.
- **The built-in blocker can be turned off for good.** Settings > Extensions has a
  switch; turning it off, or removing uBlock Origin from the list, removes it and
  records `built_in_blocker: false`, so it is not added again until the switch is
  turned back on. Private windows follow the normal profile's switch, read-only.
- **What is active is visible.** Settings > Extensions lists every extension the user
  added and whether it is on; the extension button in the toolbar shows how many are
  on and their names. WebView2 keeps the installed and on or off state in the profile
  across restarts (tested in two processes). The settings only record which extension
  IDs the user added, so WebView2's built-in extensions are never listed or removed.
- **Web content and toolbar messages cannot add extensions.** Adding happens only
  after the native folder dialog. Toolbar commands can turn on, turn off or remove
  only extension IDs the user added (checked against the saved list and the ID
  format).
- **Not available:** extension toolbar buttons, pop-ups, options pages and
  `chrome-extension:` pages (navigation to them stays blocked), so an extension runs
  with its default settings.

### Layout and the toolbar policy

- Icons are inline SVG in the toolbar's own markup. Tab icons are read from WebView2
  by the browser as PNG bytes, checked to be PNG and at most 32 KiB, and passed to
  the toolbar as `data:` URLs. The toolbar's content security policy gains only
  `img-src data:`; it still loads nothing from the network and runs only its own
  inline code. A test pins the exact policy.
- New-tab wallpapers (after v0.22.2) keep that policy. The drawn wallpapers are SVG
  `data:` URLs in the toolbar's own CSS; a test checks each refers to nothing outside
  itself (no `href`, no address but the SVG namespace, only its own `#` fragments)
  and that no other CSS `url(` exists. **Your picture** is a file the user chose:
  `wallpaper::read` refuses anything over 6 MB before reading it all and anything
  whose first bytes are not PNG, JPEG or WebP (an SVG or HTML file named `.png` is
  refused), the copy is written whole to `newtab-image` in the profile folder and
  renamed into place, and the toolbar accepts it only as a
  `data:image/(png|jpeg|webp);base64,` URL. A private window can show the saved
  picture but cannot choose one. Nothing is downloaded.

### First release

- v0.20.0 was prepared as the first published release, but the owner postponed the
  first release (2026-11-12); nothing is published yet. Builds remain **unsigned**; Windows
  SmartScreen warns about an unknown publisher. The release workflow publishes only
  when the owner runs it by hand with the publish input, from an existing tag on
  `main`, with the exact five checked files and the reviewed release notes. See
  RELEASING.md and packaging/windows/UPDATE_SECURITY.md.

## v0.24 Rust Browser's own logins on Windows

Replaces the v0.19 password boundary below for passwords; contact-detail autofill
is unchanged. Decision: `docs/adr/0001-own-login-store-on-windows.md`.

- WebView2's password saving (`IsPasswordAutosaveEnabled`) is off on every view,
  whatever the switch says. "Save and fill passwords" now switches Rust Browser's own
  logins, still off until the user turns it on.
- The store is `logins.json` in the profile's folder (`src/login_store.rs`). Each
  password is encrypted on its own with DPAPI (`CryptProtectData`, current user,
  fixed entropy, no prompt); sites and usernames are kept as written so the list
  never decrypts a password. An encrypted check value is tied to the file: a file
  that does not parse, is of another version or whose check does not decrypt
  (another account or computer) is an error and is never replaced; nothing is saved
  until it is cleared. Writes go to `logins.json.tmp` and are renamed over the file,
  so a failure leaves the old file. Any program running as the same user can decrypt
  the passwords, as with every browser on Windows.
- The form helper (`src/forms.js`, shared with Linux) runs in a script world of its
  own made through the DevTools Protocol (`src/native_forms.rs`):
  `Page.addScriptToEvaluateOnNewDocument` with `worldName`, and a
  `Runtime.addBinding` limited to that world by `executionContextName`. A new view's
  first page waits for this (at most 2 s) so it has the helper too.
- The browser keeps the numbers of the live contexts named for the helper's world
  (from `Runtime.executionContextCreated`, `...Destroyed` and `...sCleared`), with
  the frame each belongs to, and the view's top frame (from `Page.frameNavigated`).
  A message counts only from one of them in the top frame, so a frame's helper is
  refused even if its script did not return; a fill goes only to one of them, through
  `Runtime.callFunctionOn` with the username and password as call arguments, never
  as script text. A context number the engine has since given to the page's own
  world is never used, so a fill cannot reach a page script.
- Every message is at most 16 KiB, checked field by field (`src/forms.rs`), and its
  origin must be the origin the tab shows now (HTTPS, or HTTP on loopback). The
  helper reports only from the top document; the browser fills only after the user
  chooses a login in the toolbar's password panel. A submitted password stays in
  memory only until the user answers the offer, the tab closes or 5 minutes pass.
- Private windows never get the helper, never open the store and refuse fills.
- Clear browsing data with Saved passwords removes `logins.json` (also when it
  cannot be read) and WebView2's `PASSWORD_AUTOSAVE` data.
- No username or password appears in a notice, error, debug output or diagnostics
  record; notices name only the site's host. A store that cannot be read is
  reported once and not read again until saved passwords are cleared.
- Importing passwords (Settings > Import, both platforms, normal windows only) reads
  one CSV file the user chose in the system file dialog, at most 10 MiB, once into
  memory (`src/password_import.rs`); it is never copied, and the memory is freed when
  the import ends. The toolbar only asks for the dialog and gets counts, reasons and
  row numbers: no site, username or password from the file appears in the report, a
  notice, an error or the diagnostics record. A saved login is never replaced, sites
  on "Never for this site" and sites without HTTPS (loopback excepted) are skipped,
  and at most 20 logins are kept for one site. On Windows the logins are added in one
  atomic write; on Linux the keyring is unlocked
  first (a locked one hides its logins, so the import stops) and they go in one by one;
  saving an offered
  login, deleting one and clearing passwords are refused until the import ends.
- Settings > Passwords (both platforms, normal windows only) gets sites and usernames;
  no password is decrypted for it or sent to the toolbar until the user presses Show
  on a row, and then only that one. It is kept only in that row and removed when it
  is hidden, the list changes or Settings closes. There is no extra sign-in prompt, so
  anyone at an unlocked computer can read the passwords, as they could by filling them.
  On Linux only Show, Delete and Try again may ask to unlock the keyring; opening
  Settings does not.

| Threat | Mitigation | Evidence |
| --- | --- | --- |
| A page reads or forges the helper's messages | Helper in its own world; binding only in that world; messages only from live helper contexts | `native_pages_cannot_reach_the_login_helper`, `native_form_helper_runs_in_its_own_script_world` |
| A fill reaches the page's own function of the same name | Fills go only to a live helper context, as call arguments | `native_pages_cannot_reach_the_login_helper`, `only_live_contexts_named_for_the_helper_are_its_worlds` |
| A frame offers or receives a login | Helper returns at once outside the top document; the browser takes messages and fills only in the top frame's helper world; origin must be the tab's | `native_pages_cannot_reach_the_login_helper`, `only_live_contexts_named_for_the_helper_are_its_worlds` |
| Passwords in plain text on disk | DPAPI per password | `the_file_on_disk_holds_no_password_in_plain_text`, `native_logins_are_offered_saved_and_filled` |
| A damaged or foreign file is overwritten | Open refuses it; nothing replaces it | `a_file_that_cannot_be_read_or_decrypted_is_an_error_and_left_in_place` |
| An import leaks or replaces logins | Counts only leave the importer; clashes keep the saved login; no copy of the file | `no_report_error_or_debug_text_holds_a_field_from_the_file`, `native_passwords_import_from_a_csv_and_fill` |
| The toolbar page holds every password | The Passwords list carries sites and usernames only; one password is sent for one Show | `settings_lists_logins_without_their_passwords`, `native_passwords_list_searches_shows_and_deletes` |
| Private browsing leaves logins | No helper, no store, no Passwords list in private windows | `native_private_windows_never_save_passwords_or_forms` |

## v0.19 passwords, autofill and imported bookmark files

### Password saving and autofill boundary

Since v0.24 passwords follow the section above, including saving, import and
clearing; what this section says about passwords describes v0.19 to v0.23. It still
holds for contact-detail autofill.

- Passwords and form data are saved only by WebView2's own features, and only after
  the user turns on "Offer to save passwords" or "Fill in forms automatically". Both
  are off for new and existing profiles. WebView2 157 turns general autofill on by
  default and applies these settings per view (a view created later starts from the
  defaults again), so Rust Browser sets both on every content view as it is created
  and on every open view when a switch changes.
- Rust Browser never reads, decrypts, lists, exports or imports saved passwords or
  form data, and has no code that could. WebView2 stores them in the profile's
  `content` folder, protected by Windows for the user account; anyone who can sign
  in as that user, or run software as them, may be able to reach them.
- Private windows never save passwords or form data: the setting is forced off when
  each private view is created, independently of the switches, and the switches are
  refused in private windows. The toolbar view always has both off, so the address
  field never offers autofill.
- Web content cannot change these settings; they are set only from the toolbar's
  Settings panel through the existing toolbar command bridge.
- Clearing uses WebView2's `PASSWORD_AUTOSAVE` and `GENERAL_AUTOFILL` kinds only
  when those separate choices are checked; clearing history never includes them.
  WebView2 cannot remove one saved password, so clearing removes all of them.
- Password import was not offered before v0.24: the WebView2 API in use has no import interface
  (the `webview2-com-sys` 0.39.1 bindings define 266 `ICoreWebView2*` interfaces,
  none with an import member; the only password members are the autosave switches
  and HTTP basic authentication responses).

### Imported bookmark files

| Threat | Protection | Tests |
| --- | --- | --- |
| A crafted file runs script or loads content | The file is scanned as plain text by a small parser; it is never rendered, so nothing in it runs, loads, resolves entities from outside or follows paths. Only each link's `HREF` (exact attribute name, so `ICON_URI` or `FEEDURL` are never used) and link and folder text are read | Fixture and hostile-input tests in `tests/bookmark_import.rs` |
| Dangerous or misleading addresses | Only explicit `http://` and `https://` addresses that saved bookmarks accept; `javascript:` (also when written with character references), `data:`, `file:`, `place:`, `vbscript:` and addresses with a user name or password are refused and counted | `hostile_addresses_are_refused`, Edge fixture |
| Resource exhaustion | 10 MiB file limit checked before reading it all, at most 20,000 links and 32 folder levels (the whole file is refused beyond these), titles and folder names shortened, addresses over 8,192 characters refused, invalid UTF-8 refused, linear-time scanning | `size_count_and_depth_limits`, malformed-file tests |
| Partial or corrupting import | One SQLite transaction: a failure part way, a refused file or passing the 5,000 bookmark limit leaves bookmarks and folders unchanged; duplicates are skipped | Interrupted-import and limit tests |
| Reading another browser's data | Only the file the user picks in a Windows file dialog is read; no other browser's profile folder or database is opened | Code review; no such code exists |
| Web or toolbar content injecting bookmarks | The import action cannot be deserialized from toolbar messages; it is built only from the chosen file. Private windows refuse imports | `the_toolbar_cannot_send_import_entries`, private-window suite |

## Reporting a vulnerability

Report suspected vulnerabilities privately on GitHub: open the repository's
**Security** tab and choose **Report a vulnerability**. See the end of this file for
what not to include.

## v0.18 multiple windows

- All normal windows share one profile, engine environment, permission rules and
  hand-off server; nothing new is exposed to web content. Toolbar IPC is tagged
  with its own window, so a toolbar can act only on the window that holds it.
- Only the selected tab of the focused window may show a permission prompt. A
  change of tab or of focused window cancels pending requests, and closing a
  window cancels its tabs' requests and popups.
- The prompt is part of the trusted toolbar, drawn as a dropdown under the
  site-information badge over a still image of the page, so page content cannot
  cover or imitate it. It fails closed: only Allow grants, and Allow is ignored for
  the first 500 ms so a double-click in the page cannot grant by accident. Closing
  the dropdown in any way, or letting the minute pass, answers Don't allow.
- Every `other_windows` entry in `session.json` is validated like the main window
  (at most 8 windows and 64 tabs each, same address rules). An invalid entry makes
  the whole file invalid; it is backed up as `session-invalid-*.json` as before.
  The saved file stays within the existing 1 MiB limit by dropping other windows
  rather than tabs of the focused window.
- Clearing browsing data closes every other window first and waits until no page
  of a closed tab or window remains. Reopening a closed window is in memory only
  and is emptied by clearing.
- Private windows are unchanged: they never join the normal window list, are never
  saved and do not receive links.

## v0.17 links from other apps and single-instance hand-off

### Command-line links

Windows and other apps pass links on the command line. Every argument is
untrusted. The raw command line is parsed by one function (`src/launch.rs`):

- The registered form is `rust-browser.exe --single-argument %1`. Everything
  after the marker is one link, taken verbatim, so quotes, spaces or dashes in a
  link cannot become options or further links.
- Other forms accept only `--private`, `--new-window`, `--version` and `--`. Any
  other option, text that is not valid UTF-16, more than 16 links or a command
  line over 32,768 characters refuses the whole launch (exit code 2, with a
  message) before any window or profile is opened.
- A link must be an explicit `http://` or `https://` address with a valid host
  and no user name or password. Nothing becomes a search and no host is guessed.
  `file:`, `javascript:`, `data:` and app schemes are refused. Local `.htm` and
  `.html` files are not accepted, because the address bar refuses `file:` too.
- Links from other apps always open in a normal window.

### Hand-off channel

When a normal window already holds the profile, a later launch sends its links,
or a new-window request, to that window and exits. The profile lock is an
operating-system file lock, released when its holder exits for any reason, so a
crash cannot leave a stale lock; the next launch then takes over the profile.

| Threat | Protection | Test |
| --- | --- | --- |
| Remote client | `PIPE_REJECT_REMOTE_CLIENTS` | Flag only; no remote machine here |
| Another Windows user connects | Protected DACL with one entry: this user's SID. The server also requires the client process to be this user in this Windows session | DACL inspected in `the_endpoint_allows_only_this_user`; user rule unit-tested. A second account could not be created here |
| Another program owns the name first (squatting) | The first instance uses `FILE_FLAG_FIRST_PIPE_INSTANCE`; if the name is taken the server does not start and the window says so. A new instance is created before each client is served, so the name never lapses | `an_endpoint_owned_by_anything_else_is_not_used` (same name, and a PowerShell squatter) |
| Fake server receives links | The client opens the pipe at identification level (the server cannot impersonate it) and requires the server process to be this user, in this session, running this same executable | `a_fake_server_is_not_sent_the_request` (PowerShell server, same user); mutant without the executable check caught |
| Malformed, wrong version, oversized or hostile message | Fixed format: magic, version 1, kind, at most 16 links of at most 8,192 bytes, no trailing bytes. Every link is checked again with the command-line policy. Oversized messages are drained and refused | `malformed_messages_are_refused_before_dispatch` and library tests |
| Flood | At most 8 accepted requests per 10 seconds and 4 clients at once; the rest are told the browser is busy | `a_flood_is_rate_limited` |
| Hung or closing browser | The UI thread answers; after 5 seconds the client is told the browser is not responding. A closing window stops listening; a later launch waits up to 6 seconds and then takes over the profile or explains | `a_hung_browser_is_reported_not_accepted`, two-process suite |
| Channel abuse | It carries only "open these links" or "open a new window". It never runs commands, reads files or returns data: the only reply is one status byte (accepted, refused, busy, closing, not responding) | Format tests |

A process that runs as the same user in the same session can already do
anything the user can, including starting the browser with a link, so it is
outside this boundary. The second launch grants the running browser permission to
take the foreground (`AllowSetForegroundWindow`); no focus-stealing workaround is
used.

### Hand-off channel on Linux

Linux uses a Unix socket (`linux_handoff`) with the same message format, limits,
rate limit, timeouts, link checks and status replies as Windows. A private window
never listens and never hands off: each runs in its own process.

| Threat | Protection | Test |
| --- | --- | --- |
| Another user connects, or places a socket a launch connects to | The socket is in a directory checked before every use: a real directory owned by this user with no group or other access (`$XDG_RUNTIME_DIR`, or else a `handoff` folder made private in the profile). The socket is mode 0600 | `only_a_private_directory_holds_the_socket`, mode checked in `a_request_reaches_the_browser_and_its_answer_comes_back`. A second account could not be created here |
| Fake server receives links | A launch connects only to a socket owned by this user; anything else in its place is reported, and nothing is sent | `a_socket_left_by_a_crash_is_replaced_and_anything_else_is_not` |
| Stale socket after a crash | The browser binds only while holding the profile lock, so a socket already there is left over and is replaced; anything that is not a socket is never removed | Same test; checked in a live crash and relaunch |
| Malformed or hostile message, flood | The shared decoder and rate limit; a message is read for at most 2 seconds in all and never beyond the largest valid size | `malformed_and_too_many_requests_are_refused_without_reaching_the_browser` |
| Exit blocked by the channel | Stopping the server never waits on a socket that was removed meanwhile | `the_browser_can_stop_listening_even_after_its_socket_was_removed` |

The client does not check the server's process, as Windows does: the file
ownership and permission checks above stand in for it. As on Windows, a process
running as the same user is outside this boundary.

### Default browser on Linux

Make default browser (Settings > System) runs only when the user presses it. It
writes one launcher, `rust-browser.desktop`, to the user's applications folder
(`$XDG_DATA_HOME/applications` or `~/.local/share/applications`), whole and then
renamed. It then sets it through GIO as the user's default for `http` and
`https` links in `~/.config/mimeapps.list`. It claims no file types, needs no
administrator rights and changes nothing for other users. A program path with
characters the launcher's command line would have to escape (quotes,
backslashes, `$`, `%`, backticks or control characters) is refused rather than
escaped (`paths_a_command_line_would_need_to_escape_are_refused`). Links from
other apps arrive as command-line arguments and pass the same checks and
hand-off as any other launch.

### Saved passwords and form data on Linux

WebKitGTK has no password manager, so Linux has its own, behind the same
Settings switches as Windows ("Save and fill passwords", "Fill in forms
automatically"; both off by default, never in private windows). Logins and
contact details are kept in the desktop keyring (the Secret Service: GNOME
Keyring, KWallet and others, through libsecret), which encrypts them and unlocks
them with the user's login. Rust Browser writes no cryptography of its own and
keeps nothing in the profile's files.

| Threat | Protection | Test |
| --- | --- | --- |
| A page forges a login to save, or calls the fill | The form helper (`linux_forms.js`) runs in its own WebKit script world in the top frame. Page scripts run in another world and see neither its message handler nor its fill functions | Checked in the container: a probe page saw `handler=hidden fill=undefined` |
| A fill reaches the wrong site | Every message names its origin, which must be the view's own. Logins are kept per origin (`https://host[:port]`, or HTTP on loopback only) and listed only for that origin. A fill goes to the tab only if it still shows that origin | `passwords_are_kept_only_for_secure_or_local_sites`, `only_bounded_well_formed_messages_are_read` |
| A page script reads a filled password | Nothing is filled on page load. A login or contact details are filled only when the user chooses them from the key button in the address field. Values reach the page as call arguments, never as script text | GUI check in the container (fill after choosing) |
| Saving more than the user meant | A submitted login is only offered (Save, Never for this site, Not now). Its password stays in memory until it is answered, its tab closes or five minutes pass, and it never reaches the toolbar page. Contact details are saved only from a submitted form, only for known fields (name, email, phone, organization, address), never passwords or card fields | `contact_details_merge_known_fields_only`, `the_script_reports_only_what_the_browser_reads` |
| Profiles see each other's logins | Every keyring item carries a digest of its profile's folder, and every search names it | `profiles_have_separate_items` |
| Visiting a page prompts for the keyring | Listing usernames and checking for contact details never unlock the keyring. Only saving, filling, a submitted login's check, and Show, Delete and Try again in Settings > Passwords do | Design |

Clear browsing data removes this profile's saved passwords or contact details
from the keyring (checked in the container with `secret-tool`). Without a
running keyring nothing is saved, and the browser says so when asked to save or
fill.

### Built-in ad blocker on Linux (hBlock)

WebKitGTK cannot run extensions, so on Linux the built-in ad blocker is the list of
ad, tracking and malware domains that hBlock (https://github.com/hectorm/hblock,
MIT) publishes. Rust Browser downloads it; it is never shipped, because some of the
lists hBlock combines allow only non-commercial use.

| Threat | Protection | Test |
| --- | --- | --- |
| The download tells someone what the user does | A normal window requests `https://hblock.molinero.dev/hosts_domains.txt` on first start, when the kept list is a week old, or on **Update list now**: the same address every time, with a generic `RustBrowser` user agent and no cookies. Private windows never download it | Container check: one request at first start |
| A tampered or broken list | HTTPS only, validated by GIO's TLS. The response is read in 64 KiB pieces and refused past 32 MiB. Every line must be a lowercase domain (letters, digits, `-`, `_`, at least two labels, DNS lengths); one bad line, fewer than 1,000 domains or more than 8 filters refuse the whole list, and the previous list stays in use | `anything_but_hblocks_list_is_refused` |
| A domain blocks more than itself | Each domain becomes one WebKit pattern that matches that host and its subdomains only (dots escaped, anchored at the scheme and ended by `:` or `/`). Opening a listed site as the page itself stays allowed, so a link through a tracking domain keeps working | `domains_block_their_subdomains_and_covered_ones_are_dropped` |
| WebKit's rule limit | Domains covered by a listed parent are dropped (488,744 to 419,949 in November 2026) and the rest split into filters of at most 149,999 rules plus the page exemption | `large_lists_are_split_within_webkit_limits` |
| A private window writes the profile | Private windows load the prepared filters and read the switch from the normal profile; they never compile, remove or download | Container check: blocked in a private window |

The prepared list takes about 15 seconds on WebKit's own thread and about 130 MB in
the profile's `content-filters` folder, with a small `hblock.json` record of when it
was downloaded. Turning the blocker off removes both.

### Shield on Linux

WebKitGTK cannot run extensions. On Linux, Add from folder reads only an
extension's declarative blocking rules (`declarativeNetRequest` rulesets, as
uBlock Origin Lite ships them). `content_rules` translates them into WebKit
content-blocker rules, and WebKit compiles and applies them itself, before a
request leaves the browser. None of the extension's code ever runs: no
scripts, pages, buttons or settings.

| Threat | Protection | Test |
| --- | --- | --- |
| Hostile or damaged extension folder | The manifest is at most 1 MiB and must name a Manifest V2 or V3 extension. Rulesets must be relative `.json` files inside the folder with no parent steps or backslashes. There are at most 100 rulesets, 32 MiB each and 128 MiB in all. A localized name is read only from `_locales/<default_locale>/messages.json` with a checked locale name. Anything else refuses the folder | `only_enabled_rulesets_inside_the_folder_are_read`, `a_localized_name_is_read_from_the_default_locale`, `an_extension_folder_is_read_and_translated` |
| A rule blocks more than the extension would (a broken site) | A rule WebKit cannot express exactly is left out, never widened: redirects, header changes, regular expressions, request methods, excluded request domains, unknown resource types or conditions, and an exception list with a domain WebKit cannot take. Only lists that narrow a rule drop entries WebKit cannot take. A top-level visit is never blocked by a rule that does not ask for it, and an allow never lets a blocked top document load. A rule's initiator domains are checked against the frame that makes a request (`if-frame-url`, `unless-frame-url`), as in Chromium, not against the top document. A frame's own document is requested by the page holding it, which WebKit can only name as the top document (`if-domain`, `unless-domain`): the same for frames placed directly in the page | `what_webkit_cannot_express_is_skipped_not_widened`, `blocks_after_a_top_document_block_are_not_merged`, `domain_lists_narrow_safely_and_drop_covered_subdomains`, `webkit_applies_frame_and_host_conditions` (WebKit, under Xvfb) |
| A page dodges the blocker with a crafted address | A host a rule names (`||host`, request domains) must be the address's real host: what follows it is a port, then the path, query or fragment, never the `@` or `:` of a user name, so `https://allowed.test@ads.test/` does not match an allow rule for `allowed.test` | `a_named_host_ends_where_the_real_host_ends`, `webkit_applies_frame_and_host_conditions` |
| Filter text escapes its pattern | Every filter character that is not a letter, digit or `/` is escaped, and non-ASCII or control characters refuse the rule | `filters_become_webkit_patterns` |
| Web content changes the rules | Only Settings > Extensions in a normal window adds, turns on or off, or removes an extension. The toolbar commands name only saved extension IDs (32 letters `a` to `p`, derived from the folder's path as Chromium does), which are also the only identifiers given to WebKit's store | `ids_match_chromium_and_are_the_only_identifiers` |
| Memory safety at the C boundary | `linux_shield` calls WebKit's content-filter API through `webkit2gtk::ffi`, on the UI thread only. Each asynchronous call's callback reclaims its boxed closure exactly once, and every filter reference is counted and released (`Filter` clones take a reference, and `Drop` releases one) | `webkit_compiles_translated_rules` (compiles, refuses a non-rule list, loads again) |

Private windows use only the built-in ad blocker's filters (below), which they
load from the profile but never compile or remove. An extension's compiled filter is
kept in the
profile's `content-filters` folder, about 60 MB for uBlock Origin Lite's default
lists (117,031 WebKit rules from 17,811 of its rules, prepared in about 6
seconds on WebKit's own thread). It is deleted when the extension is removed or
the profile is deleted. WebKit reports nothing about what it blocked, so Linux
shows no count. A page that starts loading at startup before the kept filter
has loaded may load unfiltered; in the container checks the first page was
already filtered.

## v0.16 content tools and recovery

In website tabs, find, zoom and print target a visible website content controller. They are refused
on the local new-tab/library/settings panels. Native browser accelerators, zoom
and context menus are disabled on the trusted toolbar; custom shortcuts route to
content. No privileged IPC, host object, permission grant or TLS bypass is added
to websites. Printing uses WebView2 browser preview with normal user confirmation,
without a shell, silent output or elevation. Print/PDF output remains outside
private-profile cleanup and can contain sensitive page data.

Toolbar failure and health-response events identify their source and probe so
retired views cannot replace a healthy toolbar or cancel its current health check.
A reported hang gets a five-second grace and shares the existing restart budget;
the native watchdog did not report the deliberately hung fixture within 30 seconds.
This is bounded recovery for a reported condition, not universal hang detection.
The terminal native alert is admitted once per window. Tests and limitations:
[v0.16 validation](https://github.com/Niithursan/RustBrowser/blob/main/validation/V016.md).

Profile formats, private-window isolation, dynamic production CRT, permission and
installer safeguards are retained. Owner acceptance from an older exact build does
not qualify this modified build or authorize an RC, tag or publication.

## Post-v0.15 candidate investigation

Static CRT linking is an opt-in validation experiment, not the production default.
Direct/delay import checks do not prove every dynamically loaded module or WebView2
dependency works on a missing-runtime host. Bundled runtime security fixes require
an application rebuild; no security improvement is claimed from static linking.
No TLS, permission, private-profile, IPC or installer safeguard is relaxed.

Owner bundles contain unsigned validation artifacts, not authenticated releases.
The launcher checks the expected executable hash, installed identity and disposable
profile path; it does not authenticate a modified bundle or its publisher. Review
the source/commit and hashes through the PR. Do not open its installation shortcuts
directly, because they do not select the test profile. Foreign profiles, reparse
paths and production destinations are refused; test data is never deleted by the
launcher. Never share credentials, profile contents or private meeting links.

Qualification, owner acceptance and publication authorization are separate gates.
No RC, tag, signing identity, updater or publication is approved by automated success.
See the [investigation](https://github.com/Niithursan/RustBrowser/blob/main/validation/STATIC_CRT.md)
and [acceptance baseline](https://github.com/Niithursan/RustBrowser/blob/main/validation/RELEASE_CRITERIA.md).

## v0.14 reliability changes and their boundaries

- Engine restart reuses the same profile, private-window isolation, permission
  handler, download handler and navigation policy as ordinary tab creation. Pending
  permission prompts and popup requests are cancelled, never auto-granted. If the
  engine ends before startup security initialization finished, that initialization
  is run again before any website loads.
- A closed tab's document stays alive, hidden, for one second. It can no longer be
  shown or focused, and events from it are ignored. Clearing browsing data waits
  until every such view is destroyed before asking WebView2 to clear.
- "Reopen closed tab" keeps up to 16 addresses in memory for the running window. They
  are never written to the session file and are discarded when browsing data is
  cleared. Private windows keep theirs in memory until the window closes.
- HTTP error pages are no longer described as failed connections. Certificate
  failures are unchanged: they remain failures, and no validation bypass exists.
- The public-site survey and the test that ends the engine process are compiled only
  into the test executable. The survey enters no credentials and grants no permission.
- No new native interface is exposed to websites, no telemetry is added, and the
  installer remains unsigned: a matching SHA-256 checksum detects corruption but does
  not identify the publisher.

At v0.14, toolbar engine recovery was not addressed; v0.15 adds it. Still unresolved:
the root cause of the WebView2 crash, which is inside the engine and is avoided, not fixed; and
single-instance hand-off, which would need a new local interface between processes.

## v0.13 installation and manual updates

The new unsigned Inno installer uses a fixed per-user target, exact payload and
owned-file uninstall, separate from existing profiles/downloads. It requests no
elevation and never downloads runtimes, registers protocols/defaults, auto-launches
updates or installs a service. Profile/reparse/ownership/version/file-use checks
fail closed; they do not defeat same-account malware, hard links or path races.
The running marker is non-exclusive and session-scoped; normal/private multi-instance
semantics remain. No privileged web IPC or new Servo capability is introduced.

The manual verifier checks bounded schema/versions/names/lengths/hashes and writes
no user data. Co-hosted checksums and unsigned metadata provide no independent
authenticity. No signing root/certificate is configured, so automatic update checks,
downloads and execution remain absent. A verified signed compiler does not sign
its generated Rust Browser packages. See [threat model and signing prerequisites](https://github.com/Niithursan/RustBrowser/blob/main/packaging/windows/UPDATE_SECURITY.md)
and [user recovery instructions](INSTALL_WINDOWS.md). Mid-copy/power-loss recovery,
clean-machine prerequisites and signed distribution remain unverified.

## v0.11 production hardening

WebView2 remains the sole production engine. No Servo sandbox integration, browsing
allowlist expansion or profile sharing is introduced. Existing default-deny website
permissions, linked-popup boundaries, native external-protocol blocking, certificate
validation and separate trusted UI context remain in place. The new controlled TLS
test observes rejection of an untrusted self-signed certificate; it installs no root,
changes no certificate policy and adds no production certificate handler.

Only the exact generated toolbar document receives Rust Browser's command bridge.
Remote pages, workers, redirects and popup content receive no application IPC. The
modern native suite rechecks this boundary alongside cross-origin local storage.
Explicit Stop is distinguished from genuine connection/certificate failure; a status
9 abort is cancellation only for the same native navigation ID the host stopped.
HTTPS is connection encryption, never a claim of site trustworthiness.

Local diagnostic records accept only a fixed enum, timestamps and counts. No API
accepts URL/title/path/error strings, tokens, cookies, credentials, page/form contents
or request bodies. Private windows create no diagnostic files/worker. The normal
profile journal is bounded (128 entries/32 KiB, plus a same-sized temp), asynchronously
coalesced and never uploaded. Times/counts still reveal app usage; it is plaintext
under the Windows account's profile protections, not encrypted or anonymized data.
Inspect/confirmed clear is separate from browsing-history deletion and does not remove
bookmarks/cookies/sessions/downloads. New events may follow clearing. Corrupt/unknown
files are preserved until explicitly reset. Local reparse/ordinary-file checks do
not defend against malware running as the same account replacing files mid-operation.

Unclean-exit detection is best effort. Journal writes/marker cleanup are not a single
transaction with all engine/session/SQLite shutdown work, and missing markers do not
prove every flush succeeded. Early startup failures may have no profile/journal.
Release startup and panic feedback is static; no payload/path/backtrace or automatic
crash report is uploaded. It does not replace Runtime/OS crash reporting or restore
unsaved forms. See [architecture](https://github.com/Niithursan/RustBrowser/blob/main/ARCHITECTURE.md) and [acceptance limits](https://github.com/Niithursan/RustBrowser/blob/main/validation/DAILY_DRIVER.md).

The unsigned executable embeds version metadata and `asInvoker`, with `uiAccess=false`.
It requests no administrator access but inherits its launcher's rights; this is not
a sandbox and users should not launch elevated. Portable packages use a fixed file
allowlist and SHA-256 integrity manifest. Hashes do not authenticate the publisher.
No installer/service/updater is added; signing, authenticated updates and clean-machine
upgrade/rollback verification remain unresolved. GitHub Release publication now needs
an explicitly approved manual workflow action; this task creates no tag or release.

The development tests' fresh TLS keys, profiles, raw logs and downloaded fixture data
remain outside Git. Do not include them in issues or package artifacts. New production
features justify the version jump; the default data folder and database formats are
preserved. Older binaries may reject Light settings; use closed-profile backups for
rollback rather than editing a live SQLite database or deleting locks.

The v0.10 [rendering decision](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/SECURE_RENDERING_V010.md)
keeps the Servo host fixture-only. The synthetic diagnostic workers retain
Win32k and child-process restrictions, zero capabilities and verified token
limits. Launch first derives a restricted LUA primary token with maximum
privileges disabled and Administrators deny-only, then applies the lowbox
attributes using CreateProcessAsUserW. Both filtered and worker tokens must
be non-elevated. Failure stops launch without an original-token fallback.
They receive exactly two anonymous pipe endpoints through an
explicit handle list. The protocol accepts fixed numeric reports only and
grants no filesystem, network or browser operation. A run identifier and
fixture-origin number are not website authentication. Worker-reported
metadata must never authorize privileges.

Malformed frames, worker hangs, allocation limits and live-IPC broker
termination have controlled tests. LPAC still fails Winsock startup; its
inability to query catalog keys is evidence for investigation, not a proven
unique cause. No network timeout/nonreceipt establishes general containment.
OpenGL initialization fails under retained Win32k lockdown, and the pinned
offscreen/software paths still depend on WGL. No real Servo renderer was
launched under these restrictions. See [diagnostics](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/isolation/DIAGNOSTICS_V010.md).
The separate upstream lockfile audit and strict minimal-feature Clippy
remain failing as recorded in [validation](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/VALIDATION_V010.md).
Production audit and strict Clippy pass independently.

The v0.9 [threat model](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/isolation/THREAT_MODEL.md) keeps
arbitrary Servo browsing blocked. A separate synthetic worker validates
selected AppContainer and Job Object mechanisms. Its standard AppContainer
probe observed inconclusive loopback timeouts, and its capability-free LPAC
probe failed Winsock initialization. These results leave Servo containment
unverified. The tests create their own package identities and modify ACLs
only on newly staged synthetic files. They include journaled recovery for
their exact profile after broker termination. An AppContainer profile
can remain after a failed cleanup, which is reported.

The shared event fixture has no native bridge or network callbacks. Both
hosts accept only a bounded numeric report from their fixed document.
WebView2's test harness allows its exact generated HTML navigation. The
Servo host retains its two-file navigation and resource allowlist.
Simulated raster/device scales and dispatched DOM composition events
do not validate Windows input services, monitor changes, or physical
input latency. Servo's pinned DOM composition constructor is disabled
by default and remains unavailable in that fixture.

This is an experimental browser. Report suspected vulnerabilities privately on GitHub: open the repository's **Security** tab and choose **Report a vulnerability** (https://github.com/Niithursan/RustBrowser/security/advisories/new). Only you and the maintainer see the report. Do not report vulnerabilities in public issues, and do not include cookies, passwords, browsing profiles or personal URLs in any report.

The browser uses the installed Microsoft WebView2 Runtime. Keep that runtime and Windows updated. Remote content receives no application IPC handler; the local toolbar has a separate profile and restricted navigation. HTTP traffic is unencrypted. HTTPS does not establish trustworthiness, and certificate validation is never bypassed.

The v0.7 Servo spike is a separately launched official servoshell package, not a
production engine. Its pinned source explicitly lacks Windows OS sandbox support.
A disposable profile separates data but does not restrict the process's OS access.
Use controlled content only, without real accounts/files/device permissions. No
normal browser or Servo profile is reused. Run directories can retain cookies,
authentication metadata and SQLite data even with `--temporary-storage`; the launcher
does not claim erasure or private-mode guarantees and never deletes arbitrary data.

Preparation verifies a fixed official archive SHA-256 before extraction; launch also
checks the fixed executable digest. The adjacent native DLLs/resources must remain
from that verified extraction. No TLS bypass, arbitrary command-line flags, devtools,
WebDriver, user scripts or Rust IPC bridge is enabled. The static loopback fixture
has no host/file API or network callbacks. The small shared navigation interface
does not grant privileged capabilities to content. See
[Servo security findings](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/RESEARCH.md). Cargo audit covers the
application's locked Rust dependencies, **not** the downloaded Servo distribution
or all of its native libraries; a green application audit is not Servo certification.

The v0.8 source embedder runs as a separate executable with its own fresh marked
run directory, temporary storage, and a generated profile. Servo's content
runs in the embedder process with the pinned single-process defaults. The
pinned revision has no supported Windows content-process sandbox. Treat its
process as running with the current user's access. Supply only the two
built-in fixture pages and keep real data out of the experiment. Five profile
files remained after each verified shutdown. The run directory remains
available for inspection.

The host allows navigation to the two exact generated file URLs, with optional
fragments. The resource delegates allow only GET for those main documents. The
fixtures restrict subresources with CSP. The host denies permissions and devtools
requests, refuses new views, and supplies no external launcher, native file picker,
download destination, or Rust Browser IPC. Download refusal relies on the fixed
fixture and navigation/resource policy. The pinned API exposes no dedicated
download decision hook in this host. The experiment has no TLS bypass and permits
only the local fixture URLs. See [Servo results](https://github.com/Niithursan/RustBrowser/blob/main/experiments/servo/EMBEDDER_RESULTS.md)
for the separate upstream dependency audit and the limits of these checks.

Session URLs and provider settings are saved
in plain text within the user's local profile, protected by OS account permissions.
URLs may contain sensitive query parameters or tokens. Session files and backups
must never enter Git. Restored URLs are validated and bounded before loading. Only
HTTP(S) website navigation is allowed, with explicit URL credentials and native external
URI launches rejected. The app uses an internal blank page during clearing. Restoring
normal tabs makes network requests to those sites unless session retention is disabled.
Hidden tabs share storage within their window and can continue background activity.

Linked popup tabs use the exact opener environment/profile and native same-origin
and `noopener` behavior. The host only closes script-created popup tabs in response
to native window-close requests. Popup decisions use the Runtime's user-initiation
flag, validated HTTP(S)/blank URLs, bounded deferrals and the existing tab limit.
Opener access is standard browser access, not access to the Rust bridge. Some identity
providers reject embedded browsers; no user-agent spoofing, cookie-policy bypass,
external-protocol launch or certificate exception is installed for authentication.

Native activity observation reads request method/context classifications only; it
does not inspect payloads or record request URLs. Conservative protection can persist
for a view's lifetime after uploads/media. Unsupported observation disables automatic
sleeping for the view. Native heuristics and Keep awake are still required for
unobservable activity, including arbitrary calls, streams and generated media.
Fullscreen hides the toolbar (see above). Renderer recovery is user initiated
and may lose unsaved page state; browser-process failures can require a restart.

Session recovery validates temporary snapshots before promotion and preserves
corrupt originals using newly reserved backup names. A valid committed snapshot,
including its retention preference, always takes precedence over stale temporary
data. I/O failures are not treated as corruption or permission to reset data.
Download recovery is limited to an explicitly selected folder and recognized unlocked
ownership leases. It removes only empty directories/lease metadata, never payloads,
live transfers, reparse points or legacy unmarked staging folders. No download path
registry is added, including for private downloads. This is logical cleanup, not
secure erasure; downloaded files and abandoned payloads remain untrusted.

Eligible background views can use WebView2's optional native suspension APIs. Sleeping
does not isolate, clear or destroy a view, profile, cookies or page memory. The engine
may refuse suspension. The app protects active/pinned/Keep awake/loading views, audio,
granted permissions, downloads, pending permission requests and clearing operations;
asynchronous results are checked against stable IDs and generations. Native runtime
heuristics are additionally relied upon for operations the app cannot observe. No API
fully identifies arbitrary important JavaScript work; disable automatic sleeping or
use Keep awake for critical live sites. No security setting is weakened for performance.

The bundled new-tab page runs inside the separate trusted toolbar view. Its internal
marker is translated to a neutral content view, never enabled as a navigable remote
scheme. Favorites accept validated HTTP(S) URLs, titles use text nodes, theme values
are an enum, and remote content still has no Rust IPC. Recent history is opt-in and
unavailable privately. Normal favorites and saved tab titles can be sensitive and are
stored as plaintext settings; private new-tab preferences remain in memory only.
Turning off session URL retention removes tab titles/pins/order metadata, while
explicitly saved favorites and visual/performance preferences remain.

Private windows use separate processes and temporary profiles. On Windows, since
v0.23 (owner decision, 2026-11-26), a private window's website views are an ordinary
WebView2 profile in that window's own `private-contexts\private-<id>` folder instead
of WebView2's InPrivate mode, because WebView2 never runs extensions in InPrivate
profiles. The trade-off: while the window is open, its cookies, cache and site
storage are written to that folder on disk (removed when the window closes, or at
the next start after a crash or power loss) instead of being kept in memory.
`verify_private_storage` refuses to use a website view whose WebView2 profile is not
inside a private folder (`private_views_must_live_in_a_private_folder`); the toolbar
keeps verified InPrivate mode. Passwords and form data are never saved in private
windows. Private windows open no persistent application session store and never queue
history visits. Memory-only decisions and temporary runtime data are scoped to each
window. Directory cleanup is best effort, including after crashes. A start sweeps
only folders whose lock no live window holds and that are more than a minute old, so
it never removes the folder of a private window that is opening at the same moment
(`a_lease_still_being_made_is_not_swept`). This does not
provide anonymity, secure erasure, or protection from websites, observers, Windows
or other local software. Downloaded files and metadata persist outside the profile.

Permission prompts identify the engine-supplied origin and kind. A request remains
denied until explicitly allowed; only supported active-tab requests can be granted.
Remembered rules are scoped to an exact origin, capability and profile. New decisions
do not use WebView2's native persistence. Pending deferrals are denied on tab change,
change of focused window, navigation, shutdown or timeout. Revocation and data clearing close tabs and report
native completion or failure; an unconfirmed permission clear suppresses grants
until restart. Device access remains subject to Windows and WebView2 policy.

The app stores bookmarks, history and permission rules in `library.sqlite` using parameterized
queries. Automatic history excludes query strings and credentials and strips fragments;
titles/paths may still be sensitive. Recording can be paused, and clear-history requires
confirmation. The history manager's clear action is separate from the privacy panel's
category-based clearing of engine data, sessions and permissions.
The database, session data and recovery backups are not encrypted. Keep the profile
private and outside version control; recovery files can retain deleted historical data.

Downloads accept HTTP(S) sources and require destination selection. Server filenames
are sanitized, Windows device/stream syntax is neutralized, and no-replace finalization
retains existing files. Staging stays on the selected volume, preserving file metadata
on completion. Runtime policy failures are not bypassed. The app never opens or executes
a downloaded file; the download manager can only open a validated directory in Explorer.
Download records are not persisted. A same-user local attacker or a compromised OS is
outside this application's filesystem threat boundary. This is not a malware scanner.

Dependency security runs on pushes to main, pull requests that change dependencies and a daily schedule, which also examines the newest published version. Dependabot proposes Cargo and GitHub Actions updates; they still require review and passing checks. The release executable is unsigned. This project has not undergone an independent security review.

`.cargo/audit.toml` records three advisory exceptions, all for crates that only the Linux build uses: proc-macro-error and ttf-parser are no longer maintained, and glib has a faulty iterator that neither the browser nor any of its libraries uses. They come with GTK 3 and winit, so reassess them when wry or winit moves on. All other audit warnings remain build failures.
