# What hostile scripts can do in our design, and how browsers contain it

Issue #364, 2027-01-01, for the map #358. Our code was read on `main` at `3dc7995`; nothing was
built, run or attacked. Places in our code are given as file and line at that commit.

This is design research. It describes classes of attack, not how to carry one out. What is
recommended here is a proposal: #378 (page features), #381 (requests), #366 and #367 (cookies and
forms), #373 and #384 (the two opening gates) decide.

## The answer

**Scripts can come without rebuilding our walls, because the walls never relied on their
absence.** One exact site for each locked-down process, no network in that process, every request
written and judged by the browser, only public addresses over `https`, no cookies for other sites,
and no machine code made while running: on several of these points we are stricter than Chromium
and Firefox.

Three things change, though:

1. **Assume that a page can read all memory of its own page process and send it anywhere.**
   Browser makers gave up preventing this inside one process, and a slow interpreter is no proof
   against it. So the question for every secret is not "can the script ask for it?" but "is it in
   that process at all?". `HttpOnly` cookies, saved logins that the person did not fill in, other
   sites' answers that the page may not read, and the addresses of redirects have to stay out.
2. **Every check that protects somebody else has to be made in the browser,** because a page
   process that was taken over skips its own. What the page process may check by itself is only
   what protects the site from its own mistakes.
3. **Limits for each page load are no longer enough.** A page with scripts never finishes. Work,
   requests, saving and changes to the toolbar need limits for each span of time.

**What no browser stops** is a script of another company that the site itself included. It has all
rights of the page and can read a password as soon as it is in a field. Content Security Policy
(CSP) and checksums help only sites that use them, but ignoring them, as we do today, would make
us less safe than other browsers on exactly the careful sites. They belong before the script gate.

**Settled decisions:** none has to be given up. Decision record 0010 has to be extended, as it
says itself, and 0014's question about an outside review has to be answered. Three points that the
map settled have consequences that should be written down. See "Settled decisions" below.

## Table

"Stops today" is what the code does now. "Left" is what scripts or cookies would open, or what
`SECURITY.md` already names as an accepted risk. Sources are in the sections after the table.

| Threat | What browsers do | What our code already stops | What is left | Options |
| --- | --- | --- | --- | --- |
| **1. Bugs in the interpreter** and in the `unsafe` code of its libraries | Sandbox; V8 puts its own heap in a second sandbox; some processes may not make code | `unsafe` is forbidden in the engine (`engine/Cargo.toml:41`) and the page program (`page/Cargo.toml:37`), and allowed only in the Windows part of `page-bridge` that they use; no code can be made while running (`page-bridge/src/windows.rs:138`); lockdown read back before the process runs (`:1320`, `:1097`) | Logic errors (wrong origin, wrong object), panics, endless recursion; `unsafe` inside libraries and the standard library, now reached with values a script chooses | No `unsafe` of our own; few libraries behind script values; public tests and long fuzzing; a panic ends the page, never goes on with half a state |
| **2. Speculative execution and timing** inside one process | Separate processes for sites; no full fix in software | One exact site for each process (`src/own_tab.rs:479`, decision record 0010); files of others are asked for without cookies (`request-rules/src/question.rs:55`), and kept back when their server says so (`:213`) | Everything in the process counts as readable by the site | Keep secrets out; ask Windows for two more protections against other processes |
| **3. Precise clocks and shared memory** | Coarse clocks; shared memory only for isolated pages | No scripts, so no clock | Any clock can be amplified | No shared memory, workers or WebAssembly; a coarse clock as a second line only |
| **4. Cross-site requests and reading the answers** | Same-origin policy, CORS, response blocking outside the page process | Browser writes every header (`request-rules/src/question.rs:55`); only HTML, CSS and pictures pass (`:134`, `request-rules/src/first_bytes.rs:4`); reasons for a missing file are not told (`page-bridge/src/message.rs:293`) | CORS, preflights, scripts as a kind of file; the final address of a style sheet is told to the page process (`page-bridge/src/message.rs:288`) | Judge CORS in the request rules; never hand over an answer that the page may not read |
| **5. Requests that change something** (forged forms) | `SameSite` cookies, `Origin` header | No cookies, no forms; a link needs a click the browser counted (`page-bridge/src/session.rs:531`, `:965`) | A move to another site is the one request across sites that carries that site's cookies | `SameSite` and `Origin` from what the browser knows; no silent moves to other sites |
| **6. Home network and DNS rebinding** | New permission prompt for local addresses | Names, numbers and ports refused before a lookup (`request-rules/src/lib.rs:128`, `:144`); each address found is judged and is the one connected to (`fetching/src/connect.rs:112`, `request-rules/src/public.rs:56`, `:68`) | The router's public IPv4 address and divided networks (accepted risks) can be tried again and again, and timed | Same rules for every new kind of request; one vague failure; a limit on failed servers |
| **7. Other companies' scripts with the page's rights** | CSP, checksums, muted errors | No scripts | CSP is ignored (decision record 0010) | CSP and checksums before the gate; per-site switch |
| **8. Cookies** within reach of scripts | `HttpOnly`; cookies never handed to the page process | No cookies; no header can be chosen by a page | Cookies a script may read; which names may share a cookie | `HttpOnly` never leaves the browser; decide about the Public Suffix List |
| **9. Filled-in passwords** | Fill only after a press on browser UI, at best | Own engine fills nothing | Any script on the page reads a filled field | Fill only on the person's choice; say so; no filling into hidden fields |
| **10. Fingerprinting and tracking** | Fewer details, split storage, short-lived script cookies | No cookies for other sites; `:visited` and `:target` never match (`engine/src/css/selector.rs:547`); shipped fonts only (decision record 0012); connections apart for each tab and site (`request-rules/src/loader.rs:47`) | Scripts can measure much more; our name in every request is rare already (accepted risk) | A written list of everything a script may learn; fixed answers; a cap on script cookies |
| **11. Dialogs, windows, focus, history, clipboard** | User activation, popup blocking, skipping history entries | Refusal and stopped pages, menus and prompts are the browser's own; clicks counted by the browser; copying only when asked (`page-bridge/src/session.rs:28`); no `javascript:` links (`src/own_place.rs:225`) | All of these features | The browser decides about each from its own click count |
| **12. Using up processor, memory, network and disk** | Prompts, throttling in hidden tabs, quotas | 1 GiB hard limit every 10 ms (`page-bridge/src/windows/memory.rs:57`); hang prompt after 5 s (`page-bridge/src/conversation.rs:32`); 1,000 requests a page load (`request-rules/src/loader.rs:27`) | No limit on processor time; totals instead of rates; session saves | A limit for each script run, rates for the rest, pausing of hidden tabs |
| **13. Pages that other programs cleaned** | Parsing exactly by the standard | Parser passes the public tree tests | Our own depth limit moves elements (`engine/src/html/tree_builder.rs:26`) | Stop such a page from running scripts |

## 1. Bugs in an interpreter written in safe Rust

**How much Rust helps.** Google's V8 team says that all Chrome exploits caught in use from 2021 to
2023 began with memory corruption in a page process, and that 60% of those bugs were in V8
([V8 sandbox][v8-sandbox]). It also says that a language like Rust would not have helped V8,
mostly because its compiler makes machine code from scripts, and a logic error there becomes memory
corruption. The same text says that a memory safe language would likely catch such an error in
hand-written code of the kind an interpreter uses. We have only that part. Microsoft counted about
45% of V8's numbered flaws after 2019 as belonging to its compiler, and passes on an analysis by
Mozilla that over half of the Chrome exploits seen in use had abused one ([Edge][edge-jit]). So the
choice on the map, interpreter only, removes the largest known source of such holes. The lockdown
enforces it: Windows refuses new code in our page process (`page-bridge/src/windows.rs:138`).
Chromium does that only in some of its page processes, those for which scripts are not compiled
([Chromium][cr-launcher]).

**What Rust does not help with.**

- *Logic errors*, such as checking the wrong site or giving a script an object of another page.
  Nothing in the language notices them. This is why rule 2 above matters more than the language.
- *The `unsafe` code below us.* Rust's promise rests on libraries that use `unsafe` inside, and each
  of them needs its own proof ([RustBelt][rustbelt]). The compiler itself has known gaps: the Rust
  project's list of open reports marked as unsound had 192 entries on 2027-01-01
  ([search][rust-unsound]; many concern code nobody would write). Libraries in our page process that
  use `unsafe` have records in `docs/library-records.md`. Until now they got what a file contains;
  with scripts they can be called millions of times, in an order and with sizes the page chooses.
- *Panics.* The one advisory for the Rust script engine Boa is a wrong assumption that a script can
  break, which ends the program ([RUSTSEC-2024-0444][boa]). For us that is a stopped page, which is
  harmless. Catching the panic and going on is not: the objects may be in a state that no code
  expects. Today only picture decoders are caught that way (`engine/src/image.rs:186`), which hold
  no state of the page.
- *Recursion*, which ends a Rust program without a way to catch it. The HTML and CSS readers avoid
  it; an interpreter, its reader and its regular expressions need a counted depth too.

Chromium's own rule is to have at most two of these three: input nobody trusts, an unsafe language,
high rights ([rule of two][cr-rule2]). Our page process has the first, and of the second only the
libraries and the small Windows part of `page-bridge`, which also gives out the memory that scripts
will ask for.

**Options.** (a) The engine crate goes on forbidding `unsafe`, scripts included: recommended, and
#361 should count what that costs. (b) If speed needs `unsafe`, keep it in one small crate with its
own review. (c) A second sandbox inside the process, as V8 has: not worth it, as it protects
against machine code we do not make.

## 2. Speculative execution within one process

Processors run ahead on a guess and leave traces of what they touched. A script can make them guess
wrongly and read the traces through time differences.

**What browsers concluded.**

- The V8 team found that code it does not trust can read all memory of its process, and that no
  complete defence in software is known; they moved the boundary to processes
  ([paper][here-to-stay], [V8][v8-spectre]).
- Chromium's security team therefore assumes that active content reads everything in its process,
  and names separate processes as the real answer ([Chromium][cr-side]). The W3C's guidance for
  sites says the same ([Post-Spectre][post-spectre]).
- Firefox even turns its defences inside the script engine off where a process holds one site
  (`javascript.options.spectre.disable_for_isolated_content` in its [settings][ff-prefs]).

**Does an interpreter save us? Nobody has shown that.** The V8 authors name the dispatch loop of an
interpreter as one of the places that can be abused, and hardened their own
([paper][here-to-stay], [V8][v8-spectre]). A study of 42 language environments could carry out such
an attack against one of nine interpreters and stresses that failing with the others proves nothing
([study][speconnector]). So it is probably slower and harder for us, and we should design as if it
worked.

**Who shares our process.** Chromium and Firefox put all subdomains of a registrable domain
together by default ([Chromium][cr-iso], [Firefox][ff-process]). We do not: a site is one exact
origin, and every tab has a process of its own (decision records 0005 and 0010). We have no frames,
so no page of another site is ever in the process. What is there from others is style sheets,
pictures and soon scripts.

- These are asked for **without cookies**, and the map keeps it so. So they hold what anyone could
  have fetched from this computer's place in the network. What remains are files that a server gives
  only to certain addresses, such as a university's (accepted in decision record 0010, for a page
  process that was taken over; with scripts any page could do it).
- A server can keep a file back with `Cross-Origin-Resource-Policy`, and the browser obeys before
  the page process gets a byte (`request-rules/src/question.rs:213`).

**What has to stay out of the page process:**

| Secret | Where it stays |
| --- | --- |
| Cookies marked `HttpOnly`, also the site's own | Browser; the header is written there |
| Saved logins, their number and the names of their sites | Browser, until the person fills one in |
| Answers of other sites that the page may not read | Browser; the page process hears "failed" or "arrived" |
| Addresses a request was redirected through, and the final address where the page may not know it | Browser |
| Other tabs' addresses and titles, history, what the person typed in the address field | Browser, as today |
| Anything that names the person or their computer | Nowhere in the process: to be checked before the gate |

**Attacks on other processes.** Chromium leaves these to processors and Windows, but asks Windows
for what it offers ([Chromium][cr-side]). For its sandboxed processes it turns on limits on how
branch prediction learns across processes, and for some also a rule that no stranger runs on the
other half of the same core ([Chromium][cr-sandbox]). We do not ask for either
(`page-bridge/src/windows.rs:138`). Both fit the table of restrictions built for #302. Their cost in
speed has to be measured; the second may slow down the page process's second thread.

## 3. Clocks and shared memory

- The High Resolution Time standard asks browsers to round time to 100 microseconds or more, or 5
  for pages that isolate themselves, and says that full protection by rounding is not practical
  ([standard][hr-time]). Firefox rounds to a millisecond and varies the edges
  (`privacy.reduceTimerPrecision` in its [settings][ff-prefs]).
- Rounding slows an attack down and does not stop it. Differences can be added up until a coarse
  clock shows them: Google's demonstration for Chrome had a version that worked with clocks of a
  millisecond or worse ([Google][leaky]). Timers can be built from other features
  ([Fantastic Timers][fantastic]), from arithmetic alone ([Hacky Racers][hacky]), or left out
  entirely ([iLeakage][ileakage]).
- Memory shared between threads makes the best clock of all. Browsers give it only to pages that
  isolate themselves ([Chromium][cr-side]).
- Cloudflare goes further for the scripts on its servers: time stands still while a script runs, and
  there are no threads ([Cloudflare][cloudflare]). A page needs moving time for animations and
  waiting loops, so this does not carry over whole.

**Options for #378.** (a) No `SharedArrayBuffer`, no workers, no WebAssembly: recommended; the map
already leaves out WebAssembly. (b) All clocks (`Date`, `performance.now()`, event times, frame
times) come from one place and are rounded to the same step: recommended. One millisecond costs
ordinary sites little, but the step is a second line of defence, never the reason why something is
safe. (c) Time that stands still during one run of a script: an idea to try, as it also makes
pages easier to test; loops that wait for time to pass would end only at the limit in section 12.

## 4. Requests across sites, and who may read the answer

**What browsers do.** A page may send simple requests anywhere but read only its own site's answers,
unless the other server agrees by CORS ([Fetch][fetch-cors]). Requests that are not simple need a
question first, which never carries cookies ([Fetch][fetch-preflight]). Chromium makes these checks
outside the page process, as well as blocking answers of a kind that could not be used there
([Chromium][cr-compromised]).

**What we have.** The browser writes the whole request (`request-rules/src/question.rs:55`). A page
process only names an address and one of two purposes (`request-rules/src/lib.rs:86`). Answers pass
only as HTML, CSS or a picture with the right first bytes (`request-rules/src/question.rs:134`). That is a list of
what may pass, where others have a list of what may not.

**What has to be added, as options for #381:**

1. *Scripts as a kind of file.* A script has no first bytes to recognise. Fetch only refuses some
   declared types, such as pictures and CSV, and insists on a script type when the server asks for
   it with `nosniff` ([Fetch][fetch-mime], [nosniff][fetch-nosniff]). **Recommended: only a declared
   JavaScript type, always.** Otherwise any JSON file or page of another site could be brought into
   the process by calling it a script. Some old sites will miss a script; to be measured on the
   short list of sites.
2. *CORS judged in `request-rules`*, which has no network and no `unsafe` and is fuzzed already. The
   page process says what kind of request it wants; the browser adds `Origin` itself and compares.
   A refused answer never reaches the page process.
3. *No cookies to other sites, whatever the script asks for.* A server's permission "for everyone"
   is meant for what anyone could fetch, and the standard warns against it for servers protected
   only by address ([Fetch][fetch-basic]). Without cookies, CORS is then only about such servers.
4. *Headers.* A short list of header names a script may set, and a short list it may read. The
   standard keeps `Cookie`, `Host`, `Origin`, `Referer` and all `Sec-` names from scripts
   ([Fetch][fetch-forbidden]) and `Set-Cookie` from being read ([Fetch][fetch-setcookie]).
5. *Redirects stay hidden.* The standard does not show them to scripts, because the address may
   contain a secret ([Fetch][fetch-redirect]). Today the page process is told the final address of a
   style sheet, which it needs to resolve addresses inside it (`page-bridge/src/message.rs:288`).
   Scripts must not get it from any feature, and as section 2 says, it should then not be in the
   process either. One way: for a redirected style sheet of another site, the browser resolves the
   addresses itself. To be decided in #381.
6. *Opaque answers.* Fetch has answers that a script holds but cannot look into, kept for old
   features, and nearly the same as a network error to the script ([Fetch][fetch-opaque]).
   **Recommended: the script hears only that something arrived or not;** the contents stay out.
7. *Kept files.* `request-rules/src/kept.rs` keeps files by address. Once a file can be asked for
   with and without CORS, the two must not be mixed up.
8. *Errors.* For scripts of other sites loaded without CORS, a page sees only that there was an
   error, not its text ([HTML][html-muted]).

**Side channels across sites.** Scripts can learn from time, sizes and counts. Two classic ones
fail here already: shared connection pools ([XS-Leaks][xs-leaks]) and shared caches, because
connections and kept files belong to one tab and one site (`request-rules/src/loader.rs:47`,
`request-rules/src/kept.rs:11`). Without frames and without a link back from a window we open, a
page cannot look at another site's page either. What stays is how long an answer without cookies
takes and the size of a picture, which every browser shows.

One more comes from our own browser: find in page scrolls to the match, and a script sees the
page scroll. A page can so guess at what the person looks for. Chrome, Edge and Firefox were not
compared on this.

## 5. Requests that change something on another site

This is the one place where a request caused by one site carries another site's cookies. The map
says that only the site in the address field gets cookies. A form or an address set by a script
moves the tab there, and then that site *is* the one in the address field.

**What browsers do.** `SameSite` says whether a cookie goes along. `Strict` never does on a move
that another site caused; `Lax` does for harmless methods such as `GET`. The new cookie standard
calls `Lax` reasonable but not robust, because a page can still cause such moves, and lets browsers
be more lenient for two minutes with new cookies that say nothing
([RFC 10025][rfc10025], 5.6.7). The `Origin` header tells the server who sent a form
([Fetch][fetch-origin]).

**What we have.** A link counts only after a click that the browser itself saw, one link for each
click, within 5 seconds (`page-bridge/src/session.rs:26`, `:531`); anything else ends the page
process (`:965`). `<meta refresh>` is never followed without asking.

**Options for #366, #367 and #381.**

- The browser knows which site caused a move. It applies `SameSite` from that and writes `Origin`.
  Nothing the page process says about it may count.
- Cookies that say nothing count as `Lax`, without the two lenient minutes: recommended. Those
  exist for the last step of some logins that go through another site ([RFC 10025][rfc10025],
  8.8.6), which we do not promise.
- **A move to another site that no click caused asks the person,** with the notice we already have
  for pages that forward: recommended. Moves within a site pass, with a rate. A form that a script
  sends to another site is such a move.

## 6. The home network, and names that change their address

**The danger.** A page sends requests to a router or printer from inside the network. Or its own
name first leads to its server and then to a device at home, so that the browser takes both for the
same site (DNS rebinding, [Jackson et al.][rebinding]).

**What browsers do.** Chrome asks the person before a public site may contact local addresses, since
version 142 ([Chrome][lna-chrome]). Firefox's source has the same switched on
(`network.lna.enabled` and `network.lna.blocking` in its [settings][ff-prefs]). The draft standard
says that the address really connected to has to be judged, each time ([draft][lna], 5.2).

**What we have is stricter.** Local addresses are refused altogether. The list of addresses that is
judged is the list that is connected to (`fetching/src/connect.rs:112`), for each new connection,
and so are addresses in this computer's own part of the network (`request-rules/src/public.rs:68`).
Rebinding also fails for a second reason: everything goes over `https` on port 443, and a device at
home has no certificate for the attacker's name.

**What is left** is known and accepted (`SECURITY.md`, "Risks we accept"): the router's public IPv4
address and other parts of a divided network. Today a page can only name such an address, in a
picture for example, and hardly hears what came of it. Scripts can go through many, repeat them and
take the time. They still need a valid certificate for an answer, but the time until a failure can
tell whether something is there.

**Options.** (a) The same function judges every new kind of request, and no second way to connect is
added: recommended. (b) Scripts hear one failure for all reasons. (c) A limit on how many servers
that fail a page may try in a span of time. (d) Delaying failures to a fixed step: not recommended
at first, as it slows honest pages.

## 7. Scripts of others with the page's rights

**How common it is.** In 2012, 88% of the 10,000 most visited sites included a script from another
server ([Nikiforakis et al.][include]). A study of 50,000 sites found such scripts collecting whole
pages, including passwords, and using the browser's login filling to learn who the visitor is
([Acar et al.][acar]). The map decides that such scripts run.

**What browsers do.** They give sites tools.

- *CSP* lets a site say where scripts may come from, whether scripts inside the page run, and where
  data may be sent. It is meant as a second line of defence, and cannot fully stop data from leaving
  ([CSP][csp], 1 and [8.6][csp-exfil]).
- *Checksums* (Subresource Integrity) let a site pin the exact script. For files of other sites they
  need CORS, or else a page could test what an unreadable file contains ([SRI][sri], 5.3).

**Today we ignore CSP** (decision record 0010), which was right without scripts. With scripts, a
comment on a careful site that smuggles in a script would run in our browser and not in others.

**Options.** (a) Both, before the script gate: recommended. At least `script-src` with its nonces
and hashes, `default-src`, `connect-src`, `img-src`, `style-src`, `form-action` and `base-uri`.
`script-src`'s check of scripts inside the page is made in the page process, where it protects the
site from its own mistakes; what concerns requests can also be checked in the browser. A rule we do
not understand must count as the stricter reading. (b) No scripts on sites with a CSP until it
works: safe and simple, but it hits the careful sites. (c) Ignoring it: not recommended.

The per-site switch on the map turns off all scripts. A switch for other companies' scripts only
would stop most of this section, and would break many pages. It is a question for #381.

## 8. Cookies and storage

**What browsers do.** `HttpOnly` keeps a cookie from scripts ([RFC 10025][rfc10025], 4.1.2.6).
Chromium goes further: such cookies are not handed even to a page process that asks wrongly, and a
page process can neither read nor set another site's ([Chromium][cr-compromised]).

**What follows for us.**

- The browser process (or the network process, #366) holds all cookies and writes the header. The
  page process gets only the list that a script may read, for its own site, when a script asks.
  A test should search the process's memory for an `HttpOnly` cookie and not find it.
- **A rule on the map has a hole by design.** "Only the site in the address field sets cookies"
  holds for answers from the network. A script of another company runs as the page and sets cookies
  as the page. For this reason WebKit deletes cookies and storage written by scripts after 7 days in
  which the person did nothing on that site ([WebKit][webkit-tp]). Recommended for #366 and #382.
- **Shared cookies need a list we do not have.** A cookie may be meant for a whole domain. Without
  the Public Suffix List a browser cannot tell `example.com` from `co.uk`, and cookies could leak
  between strangers ([RFC 10025][rfc10025], 8.9). Decision record 0010 chose to live without the
  list. Either we ship it for cookies, or we keep every cookie to the exact host that set it, which
  breaks signing in on sites that use several names. Besides, even correct sharing lets one
  subdomain overwrite another's cookies (8.6). For #366.
- Storage for scripts (#382) follows the exact origin and needs a size limit, one place to clear it
  together with cookies, and a rate for writing ([HTML][html-tracking]).

## 9. Passwords that were filled in

Once a password is in a field, every script of the page can read it. This is so in every browser.

**What browsers do.** Filling without asking was shown to hand over many passwords at once
([Silver et al.][silver]). Chromium's guidance is that a password should enter the page process only
after a press on the browser's own surface, seen by the browser process ([Chromium][cr-side]). The
map has exactly this: only when the person chooses one, only on its exact site.

**What to add, for #370.**

- The browser checks the site against the address it shows, never against what the page process
  says, and only for the tab in front.
- Only a field that can be seen is filled, and only the login that was chosen. Whether it can be
  seen is judged in the page process, so this helps against pages that trick, not against one that
  took its process over.
- Filling a stand-in and putting the real password into the request when it is sent would keep it
  out of the process. This was proposed and built for Firefox ([Stock and Johns][stock]). It works
  only for plain forms: it fails where a script reads the field or sends the login itself, which the
  authors met on some of the 4,000 sites they looked at. It is worth trying for milestone 3, where
  no scripts run: then the password never enters the page process.
- What the person types cannot be protected in this way.

## 10. Fingerprinting and tracking

**What is known.** The W3C's guidance says that complete prevention is not plausible, and asks to
keep the surface small and to mark it ([W3C][fp]).

**Where we stand.** Our name and version in every request already make a visitor nearly unique, which
is an accepted risk in `SECURITY.md`. So hiding small details does not make the owner anonymous.
It matters for the day when more people use the browser, and because details once given are hard to
take back. Two things are decided by the map: no cookies for other sites, and never posing as
another browser.

**Options.**

- **A written list of everything a script can learn about the computer or person,** checked by a
  test that fails when a new one appears: recommended. Proposed contents: our name, language, time
  zone, size of the page area and zoom, light or dark. The screen is said to be the page area. No
  number of processor cores, memory size, battery, devices, or installed fonts.
- Drawing and text: we draw everything ourselves with shipped fonts, so a picture that a script
  draws and reads back should be the same on every computer. That is unusual and worth keeping; the
  stored pictures are already the same on Windows and Linux.
- Storage is for one site only, so a script cannot recognise a visitor across sites with it. It can
  hand an identifier on in links, which every browser allows ([HTML][html-tracking]).
- `:visited` never matches (`engine/src/css/selector.rs:547`). It has to stay so for scripts.

## 11. Dialogs, windows, focus, history and clipboard

**What browsers do.** The HTML standard ties such features to *user activation*: a press or key in
the last few seconds, used up by some of them ([HTML][html-activation], [list][html-gated]).
Chromium notes that its page process can still claim a press that never happened
([Chromium][cr-compromised]). Our browser receives every press itself and counts it
(`page-bridge/src/session.rs:345`), so it can decide alone. That is a real advantage to keep.

| Trick | Proposal for #378 |
| --- | --- |
| `alert` and the like hold the tab and pose as the browser | Drawn by the browser over the page area only, with the site's name, only for the tab in front; text cut; a way to silence them from the second one on; the standard allows leaving them out ([HTML][html-dialogs]). The time limit for scripts does not run meanwhile |
| Windows and tabs without end | One new tab for one press, used up by it, never with a link back to the opener. Without a press, nothing opens |
| Moves to other sites | See section 5 |
| Filling the Back list | `pushState` only within the site, checked by the browser, which keeps the address field ([HTML][html-rewrite]). Entries made without a press are skipped by Back, as in Chromium ([Chromium][cr-history]). The list already holds 50 at most (`src/own_place.rs:752`); a rate is needed (Firefox: 200 in 10 seconds, [settings][ff-prefs]) |
| Keeping the person on the page (`beforeunload`) | Left out: recommended. Closing a tab never waits for a page |
| Taking the keyboard | Focus moves only inside the page, and only while the page area has it. Never from the address field, find bar or a prompt |
| Clipboard | No reading, no writing by scripts at first. A `copy` event may be told to the page but not change what is copied; today the browser takes one answer to the person's own copy, within 2 seconds (`page-bridge/src/session.rs:28`) |
| Pictures that look like the browser | A page can draw anything inside its area, in every browser. So no fullscreen for pages at first, and nothing of ours may look as if it belonged to the page |
| Title and address changing all the time | Titles are paced (`src/title_pace.rs:20`). Everything else a script can change in the toolbar needs the same; `SECURITY.md` names two that have no limit yet |

## 12. Using up the computer

**What browsers do.** The HTML standard lets them limit scripts in time and memory, ask the person,
or slow scripts down ([HTML][html-kill]). Firefox asks after 10 seconds (`dom.max_script_run_time`
in its [settings][ff-prefs]). Hidden tabs in Chrome run timers once a second, and after five minutes
long chains of them once a minute ([Chrome][throttle]).

| What | Today | With scripts |
| --- | --- | --- |
| Processor | A page process that does not answer for 5 seconds is offered to be closed (`page-bridge/src/conversation.rs:32`) | The interpreter has to stop at fixed intervals and answer, like every other long work. Then a script that never ends no longer looks like a hang, so **it needs a limit of its own** and the same prompt. The job has no limit on processor time (`page-bridge/src/windows.rs:1071`) |
| Hidden tabs | Give up their picture (`page-bridge/src/message.rs:568`) | Scripts pause after a while, or run rarely. Pausing all is simplest; to decide in #378 |
| Page before | Kept beside the next page, often in the same process | Its scripts must not run until it comes back |
| Memory | 1 GiB, checked every 10 ms and by Windows (`page-bridge/src/windows/memory.rs:57`); the engine estimates 850 MiB itself (`engine/src/flow.rs:130`) | The script heap counts in that estimate, so that a script gets an error before the whole page ends. Strings and arrays check their size before they take it |
| Network | 1,000 requests, 900 pictures and 64 MiB a page load; 8 at once (`request-rules/src/loader.rs:14`, `:23`, `:27`) | A page that stays open for hours reaches any total. Limits for a span of time, and at once for what scripts may upload. Otherwise a visitor's computer can be used to flood another server |
| Disk | Little is written for a page beyond history and session; titles alone save at most every 5 seconds (`src/title_pace.rs:26`), other changes at once | Addresses changed by scripts need the same pacing; storage needs a size and a rate |
| Messages to the browser | At most 256 wait, 64 in one look (`page-bridge/src/conversation.rs:41`, `:43`) | Enough, if each new message is as cheap to handle as today's |
| Regular expressions | None | Can take exponential time by design; they count toward the same limit |

The browser has to enforce the limits on network, disk and messages, because a page process that was
taken over ignores its own. Memory is enforced from outside already. Processor time is not: such a
process could use its cores for as long as its tab is open. Windows can limit the processor time of
a job, which is an option to measure.

## 13. Pages cleaned by another program

Many sites clean what visitors write with a program on the server or a script, and trust that the
browser reads the result the same way. Where two readers differ, harmless text becomes a script; the
HTML standard describes this for text that is read twice ([HTML][html-mxss]). Without scripts it did
not matter. Two places to look at:

- *Our depth limit.* Elements more than 512 deep are moved out of their place
  (`engine/src/html/tree_builder.rs:26`). Other browsers have limits of their own, which were not
  compared. Simplest: no scripts run on a page that reached it.
- *Encodings.* A page that does not declare one is a known way in when the browser guesses an
  unusual encoding ([Sonar][sonar]). We guess only between UTF-8 and windows-1252
  (`engine/src/encoding.rs:102`), which avoids that case.

The 206 public tests for reading parts of a page (fragments) have been left out so far
(`engine/tests/wpt-tree/README.md`). `innerHTML`
needs them, and they should pass before the gate.

## Settled decisions

| Decision | Verdict |
| --- | --- |
| 0005: one locked-down process for each page | Stands, and carries most of the weight. Scripts confirm it |
| 0008: one network process | Stands. If cookies pass through it, a network process that was taken over sees them. #366 should say so in the accepted risks |
| 0009: `ureq` and `rustls` | Stands. Sending form data and CORS questions are new uses of it |
| 0010: a site is one origin | **Has to be extended**, as it says itself: scripts as a kind of file, CORS, CSP and `SameSite`, requests without an end, the Public Suffix List for cookies, and the final address of redirected style sheets. Its accepted risk ("without cookies or sign-ins") is no longer true after the first gate and needs the owner's new yes |
| 0011: memory | Stands. The script heap joins the estimate; a limit on processor time joins the limits |
| 0014: two gates, no outside review | **Its question has to be answered.** A proposal is below |
| Map: interpreter only, no WebAssembly | Stands. It removes the largest known source of holes |
| Map: scripts of other companies run | Stands, with this cost: they can read and send everything on the page |
| Map: only the site in the address field sets cookies | Stands for answers from the network. Scripts of others can still set cookies as the page |
| Map: logins filled only when chosen | Stands. Scripts on the page can read them from then on, which the person should be told once |

## Proposal: conditions for the gate to cookies and form data (#373)

*These are proposals.* No scripts run yet. What is new is that a page process holds pages behind a
login, and that a request can change something.

1. **Cookies never enter a page process.** No message can carry one, and a test searches a real page
   process's memory for a planted cookie.
2. **Only the browser decides which cookies go along:** the site in the address field only,
   `SameSite` from what the browser knows. The matching public tests pass, and every test that fails
   is explained and is no leak.
3. **The question of shared cookies is decided,** with a test for names such as `co.uk`.
4. **A form is sent only after a press that the browser saw.** To another site, the person sees where
   it goes. The browser writes `Origin`. A form with a password to another site asks first.
5. **`form-action` of CSP is obeyed.**
6. **Logins are filled only as the map says,** tested with a hostile page process that claims to be
   another site.
7. **On disk** cookies are encrypted for the Windows account, clearing removes them, and neither logs
   nor diagnostics nor the session file contain cookies or form data.
8. **Nothing that names the person is in a page process's memory,** tested with planted markers.
9. **New readers** (cookies, form encodings) are fuzzed as long as those before the last gate.
10. **Agents that did not write the code attack it,** as in #220, and what they find is fixed.
11. **The owner accepts the changed risks in writing,** above all that a page process that was taken
    over can now send out what is behind a login.
12. **Throwaway accounts only,** until the script gate has passed or an outside review took place.

## Proposal: conditions for the gate to scripts (#384)

*These are proposals.* They come on top of the ones above.

1. **The engine forbids `unsafe`,** and each library that script values reach has a review or record
   that looks at just that.
2. **Hostile scripts end at most their own page.** Endless loops, endless promises, deep recursion,
   huge strings and arrays, and slow regular expressions are tested in real page processes, while the
   browser and another tab go on working.
3. **The interpreter is fuzzed** alone and together with the page's tree, for an agreed number of
   processor-hours, without a find in the last stretch.
4. **CORS, response checks, CSP and checksums work.** The public tests for them run in our runner. No
   failing test lets something through that should be blocked.
5. **An inventory of the page process's memory** is written down, and a test with planted markers
   confirms it: `HttpOnly` cookies, saved logins, refused answers, redirect addresses, other tabs.
6. **Every new message is judged in the browser,** has a limit in size and rate, and has a test with
   a page process that abuses it. The fuzz target for messages covers them.
7. **Nothing opens, moves to another site, shows a dialog or touches the clipboard** without the
   browser's own count of presses or a question to the person.
8. **Limits for each span of time** hold for requests, uploads, storage, history and the toolbar.
   Hidden tabs and the page before are paused.
9. **The list of what a script can learn** is complete and tested.
10. **No shared memory, workers or WebAssembly.** All clocks are rounded in one place.
11. **Two switches:** one for each site, and one constant that turns scripts off everywhere, tried
    out as `SECURITY.md` describes for the last gate.
12. **Fresh agents attack it,** with the assumption that the page process is already lost.
13. **An outside review** of the part described below, with its serious findings fixed.

## Proposal: what an outside review could look like

*This is a proposal. No firm was asked and no price was looked up.*

**What should be reviewed.** Not the whole engine. Our promises are made so that they hold even when
the page process is lost, so the border around it matters most, and it is small: `page-bridge` (the
lockdown, the messages and their rules), `request-rules` with CORS and cookies, `fetching`'s choice of
addresses, and the places where the browser acts on what a page process says. The interpreter is large
and changes often; fuzzing and public tests find more there for the same effort. A reviewer could
spend a small part on the libraries' `unsafe` that scripts can reach.

**When.** The border could be reviewed **before** scripts are finished, once the new messages are
designed: changes are cheap then. What a review finds late is often in the design.

**Who.** A person or firm that has published work on browser sandboxes on Windows or on the web's
rules for sites, and that had no part in writing this. Not an agent of the kind that wrote the code,
which 0014 already calls not independent.

**What they get.** The code, the threat list in `SECURITY.md`, the decision records, this note, the
report of #220, a build with a hostile page program, and our test server. They attack only that and
their own computer.

**What comes out.** A list of findings by seriousness, a second look after the fixes, and a report
that is published once everything serious is fixed.

**Three sizes to choose from.**

| | What | Good for |
| --- | --- | --- |
| Small | One experienced person reads the border's design and messages and discusses them | The owner's own builds, throwaway accounts |
| Middle | The small one, and an attack on the running border with a hostile page program | Recommended before the switch for scripts is in a public release |
| Large | The middle one, and the interpreter and the browser's surface | Before the own engine becomes the default |

Recommended: the small one as a condition of the script gate, the middle one as a condition of the
release gate. If no reviewer is found or affordable, the honest alternative is to stay with agents,
say so plainly, and keep scripts out of public releases.

## What is not proven

- **Whether speculative execution can be abused in our interpreter.** It does not exist yet. Theory
  and one study say that interpreters are not immune; no source says how practical it is. The design
  should not depend on the answer.
- **What the two further Windows restrictions cost in speed,** and whether they work in our lockdown.
- **How many of the short list's sites** serve scripts with a wrong type, need shared cookies, or read
  a filled password by script.
- **How other browsers behave with find in page and with very deep pages.** Not compared.
- **Whether drawing stays the same on every computer** once scripts can read it back. Our stored
  pictures suggest it for two systems.
- Firefox's and Chromium's behaviour is taken from their source and documents on the day given below,
  not tried. Settings in Firefox's source can differ in a shipped version.
- The studies of other companies' scripts are from 2012 and 2020. Numbers today may differ.

## Sources

All read on 2027-01-01. Living standards: HTML at commit `09c7651`, Fetch at `a6bf604`. Chromium at
`4379a8b`, Firefox at `d64069d`.

- Standards: [HTML][html-kill], [Fetch][fetch-cors], [CSP 3][csp] (2026-12-08),
  [Subresource Integrity][sri] (2026-03-20), [High Resolution Time][hr-time] (2026-11-06),
  [RFC 10025][rfc10025], cookies (December 2026, replaces RFC 6265),
  [Local Network Access][lna] (draft, 2026-12-30), [Post-Spectre Web Development][post-spectre]
  (draft, 2021-03-16), [fingerprinting guidance][fp].
- Chromium: [side channels][cr-side], [compromised page processes][cr-compromised],
  [site isolation][cr-iso], [rule of two][cr-rule2], [history][cr-history],
  [sandbox][cr-sandbox], [page process start][cr-launcher]. Chrome: [local network][lna-chrome],
  [timers][throttle]. V8: [sandbox][v8-sandbox], [Spectre][v8-spectre].
- Firefox: [settings][ff-prefs], [processes][ff-process]. WebKit: [tracking][webkit-tp]. Edge:
  [without the compiler][edge-jit].
- Papers: [Spectre is here to stay][here-to-stay] (2019), [Spectre in 42 environments][speconnector]
  (2021), [Fantastic Timers][fantastic] (2017), [Hacky Racers][hacky] (2022), [iLeakage][ileakage]
  (2023), [RustBelt][rustbelt] (2018), [DNS rebinding][rebinding] (2007),
  [You are what you include][include] (2012), [No boundaries][acar] (2020),
  [Password managers][silver] (2014), [Stand-in passwords][stock] (2014).
- Others: [Google's demonstration][leaky] (2021), [Cloudflare][cloudflare], [XS-Leaks][xs-leaks],
  [Sonar on encodings][sonar], [RustSec on Boa][boa], [Rust's open soundness reports][rust-unsound].

[v8-sandbox]: https://v8.dev/blog/sandbox
[v8-spectre]: https://v8.dev/blog/spectre
[edge-jit]: https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/
[cr-side]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/docs/security/side-channel-threat-model.md
[cr-compromised]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/docs/security/compromised-renderers.md
[cr-iso]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/docs/process_model_and_site_isolation.md
[cr-rule2]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/docs/security/rule-of-2.md
[cr-history]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/docs/history_manipulation_intervention.md
[cr-sandbox]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/sandbox/policy/win/sandbox_win.cc#477
[cr-launcher]: https://chromium.googlesource.com/chromium/src/+/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/content/browser/renderer_host/renderer_sandboxed_process_launcher_delegate.cc#146
[ff-prefs]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/modules/libpref/init/StaticPrefList.yaml
[ff-process]: https://firefox-source-docs.mozilla.org/dom/ipc/process_model.html
[webkit-tp]: https://webkit.org/tracking-prevention/
[lna]: https://wicg.github.io/local-network-access/#dns-rebinding
[lna-chrome]: https://developer.chrome.com/blog/local-network-access
[throttle]: https://developer.chrome.com/blog/timer-throttling-in-chrome-88
[post-spectre]: https://www.w3.org/TR/2021/WD-post-spectre-webdev-20210316/#threat-model
[hr-time]: https://www.w3.org/TR/hr-time-3/#clock-resolution
[fp]: https://www.w3.org/TR/fingerprinting-guidance/
[csp]: https://www.w3.org/TR/CSP3/#intro
[csp-exfil]: https://www.w3.org/TR/CSP3/#exfiltration
[sri]: https://www.w3.org/TR/sri-2/#cross-origin-data-leakage
[rfc10025]: https://www.rfc-editor.org/rfc/rfc10025
[fetch-cors]: https://fetch.spec.whatwg.org/#http-cors-protocol
[fetch-preflight]: https://fetch.spec.whatwg.org/#cors-preflight-fetch
[fetch-mime]: https://fetch.spec.whatwg.org/#should-response-to-request-be-blocked-due-to-mime-type?
[fetch-nosniff]: https://fetch.spec.whatwg.org/#should-response-to-request-be-blocked-due-to-nosniff?
[fetch-basic]: https://fetch.spec.whatwg.org/#basic-safe-cors-protocol-setup
[fetch-forbidden]: https://fetch.spec.whatwg.org/#forbidden-request-header
[fetch-setcookie]: https://fetch.spec.whatwg.org/#forbidden-response-header-name
[fetch-redirect]: https://fetch.spec.whatwg.org/#atomic-http-redirect-handling
[fetch-opaque]: https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
[fetch-origin]: https://fetch.spec.whatwg.org/#origin-header
[html-kill]: https://html.spec.whatwg.org/multipage/webappapis.html#killing-scripts
[html-muted]: https://html.spec.whatwg.org/multipage/webappapis.html#muted-errors
[html-activation]: https://html.spec.whatwg.org/multipage/interaction.html#user-activation-processing-model
[html-gated]: https://html.spec.whatwg.org/multipage/interaction.html#user-activation-gated-apis
[html-dialogs]: https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#cannot-show-simple-dialogs
[html-rewrite]: https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten
[html-mxss]: https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#sanitizer-security-mxss
[html-tracking]: https://html.spec.whatwg.org/multipage/webstorage.html#user-tracking
[here-to-stay]: https://arxiv.org/abs/1902.05178
[speconnector]: https://arxiv.org/abs/2111.12528
[fantastic]: https://gruss.cc/files/fantastictimers.pdf
[hacky]: https://arxiv.org/abs/2211.14647
[ileakage]: https://ileakage.com/files/ileakage.pdf
[rustbelt]: https://plv.mpi-sws.org/rustbelt/popl18/paper.pdf
[rebinding]: https://crypto.stanford.edu/dns/dns-rebinding.pdf
[include]: https://securitee.org/files/jsinclusions_ccs2012.pdf
[acar]: https://petsymposium.org/popets/2020/popets-2020-0070.pdf
[silver]: https://www.usenix.org/system/files/conference/usenixsecurity14/sec14-paper-silver.pdf
[stock]: https://swag.cispa.saarland/papers/stock2014protecting.pdf
[leaky]: https://security.googleblog.com/2021/03/a-spectre-proof-of-concept-for-spectre.html
[cloudflare]: https://blog.cloudflare.com/mitigating-spectre-and-other-security-threats-the-cloudflare-workers-security-model/
[xs-leaks]: https://xsleaks.dev/docs/attacks/timing-attacks/connection-pool/
[sonar]: https://www.sonarsource.com/blog/encoding-differentials-why-charset-matters/
[boa]: https://github.com/rustsec/advisory-db/blob/main/crates/boa_engine/RUSTSEC-2024-0444.md
[rust-unsound]: https://github.com/rust-lang/rust/issues?q=is%3Aissue+is%3Aopen+label%3AI-unsound
