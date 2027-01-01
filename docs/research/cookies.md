# Cookies: who stores them, who gets them, and how they stay out of page processes

Research for issue #360, read and measured on 2027-01-01. Everything under "Options and proposals" is a proposal; the owner decides.

## Short answer

1. **The standard in force is [RFC 10025][rfc] (December 2026).** It replaced RFC 6265. Its "draft 6265bis" rules are now the rules: `SameSite`, name prefixes, a longest life of 400 days, and limits on size.
2. **Chromium and Firefox keep page processes away from cookies.** They attach the `Cookie` header outside the page process, and remove `Set-Cookie` before the answer reaches it. Scripts get only cookies without `HttpOnly`. For us we propose the **browser process** (proposal 1): it already writes every request and reads every answer. The network process sees cookies only as they pass through. The page process never sees one, not even in milestone 3's forms.
3. **"Only the site in the address field has cookies" does not stop forged forms.** It stops forged pictures, frames and scripts. A form on `evil.example` that posts to `bank.example` opens the bank in the address field, so the bank's cookies would go along. Three things protect: `SameSite` (with a missing one treated as `Lax`), the `Origin` header on every `POST`, and `Sec-Fetch-Site`. We propose to have all three before the gate for cookies and form data opens (proposals 6, 7 and 13).
4. **Cookies need the public suffix list, which decision record 0010 left out.** It is needed three times: to refuse `Domain=co.uk`, to say what "same site" means for `SameSite`, and for `Sec-Fetch-Site: same-site`. The list can stay out of everything else: a page process still belongs to one exact origin (proposals 4 and 5).
5. **`Domain` cookies are common.** Of the 30 public pages asked on the day, 11 set one, GitHub, Wikipedia, Reddit, Stack Overflow and Dropbox among them.
6. **No library does what we need.** `cookie_store`, the usual one, follows the old standard and has no limits and no `SameSite` rule. We propose our own jar, as a small package without network, files or `unsafe` (proposal 12).
7. **On disk we propose one file, encrypted as a whole with DPAPI** (proposal 10). The login store already uses DPAPI for each password. 600 KB took 32 ms to encrypt.

## 1. The standard

[RFC 10025][rfc], "Cookies: HTTP State Management Mechanism", is a Proposed Standard of December 2026 that [obsoletes RFC 6265][rfc-info]. A successor, [layered cookies][layered], is in work. Its last version (-02) expired on 2026-11-22, but the Fetch standard already refers to it. It moves the browser's part into Fetch and HTML, and adds two name prefixes.

| Subject | Rule | Section |
| --- | --- | --- |
| Reading | Split at the first `;`, then the first `=`. Spaces at the ends go. A control character other than a tab refuses the cookie. Nothing is percent-decoded. A cookie without a name is allowed | [5.6][r56] |
| Size | Name and value together over 4,096 bytes: cookie ignored. An attribute's value over 1,024 bytes: that attribute ignored | [5.6][r56] |
| Life | `Max-Age` wins over `Expires`. At most 400 days should count. With neither, the cookie ends with the "session", which each browser defines | [5.5][r55], [5.7][r57] |
| Dates | A forgiving reader of its own, with two-digit years | [5.1.1][r511] |
| `Domain` | Without it, only the exact host gets the cookie. With it, that domain and every host below. A server can name its own host or one above it, never a sibling or a public suffix | [5.1.3][r513], [5.7][r57] steps 7 to 10 |
| `Path` | Limits where a cookie is sent. It is no protection between parts of a server | [5.1.4][r514], [8.5][r85] |
| `Secure` | Accepted and sent only over a secure connection | [5.7][r57] steps 12 to 16 |
| `HttpOnly` | Hidden from scripts, which can neither set nor replace one | [5.7][r57] steps 14, 15, 23 |
| Prefixes | `__Secure-` needs `Secure`. `__Host-` also needs `Path=/` and no `Domain`. Upper and lower case count as equal | [5.4][r54], [5.7][r57] steps 20 to 22 |
| `SameSite` | See section 3. `None` needs `Secure` | [5.2][r52], [5.6.7][r567], [5.7][r57] steps 17 to 19 |
| Which answers | Any answer may set cookies, redirects and errors included | [5.3][r53] |
| Identity | Name, domain, host-only or not, and path. A new one replaces the old but keeps its time of creation | [5.7][r57] step 23 |
| Sending | One line; longer paths first, then older cookies. A cookie whose domain has become a public suffix is not sent | [5.8.3][r583] |
| Numbers | Room for at least 50 cookies a domain and 3,000 in all. First out: expired ones, then those of domains with too many, always the longest unused first | [6.1][r61], [5.7][r57] |

Two more prefixes, `__Http-` and `__Host-Http-`, also demand `HttpOnly`. They are in the [layered draft][layered-prefix], not in RFC 10025, but [Chromium][cr-prefix] and [Firefox][fx-prefix] already check both.

**Cookies are weaker than origins.** They ignore the port and the scheme ([8.5][r85]), and a host can set a cookie for the domain above it, which its siblings then receive ([8.6][r86]). The first is closed for us: we speak only `https` on port 443. The second is not. Only `__Host-` protects a server from it.

## 2. Chromium and Firefox

| | Chromium | Firefox |
| --- | --- | --- |
| Store lives in | The [network service][cr-jar], which the browser process starts and normally runs as a process of its own | The [parent (browser) process][fx-service] |
| Attaches `Cookie` | In the network code, [for each hop][cr-attach], from the page's initiator, the redirects so far and the method | In the parent process |
| Reads `Set-Cookie` | In the [network code][cr-save], before anything else hears of the answer | In the parent process |
| What a page process gets | Headers [without cookies][cr-strip]. Scripts ask through an [interface][cr-restricted] bound to the process's own site, which checks each address asked for | Headers [without `Set-Cookie`][fx-strip] and without [`Cookie`][fx-strip-req]. Cookies for scripts, where an `HttpOnly` one arrives [without its value][fx-httponly] |
| Cookies for a domain | [180, cut to 150][cr-limits], counted for the [registrable domain][cr-key] | [180, cut to 150][fx-limits] |
| In all | 3,300, cut to 3,000. Those used in the last 30 days stay as long as possible | 3,000 |
| Longest life | [400 days][cr-life] | [400 days][fx-life] |
| Missing `SameSite` | `Lax`, but a cookie [at most 2 minutes old][cr-2min] also goes with a cross-site `POST` | [No protection][fx-lax]: the switch for `Lax` is off |
| Redirects through another site | [Ignored][cr-chain] for `SameSite` | Counted: [one makes the request cross-site][fx-foreign], so `Strict` cookies stay behind |
| Third-party cookies | Not studied here; the map rules them out | [Kept apart by top site][fx-behaviour] |
| On disk | SQLite. Values encrypted, names and hosts readable. Written [every 30 s or 512 changes][cr-flush] | SQLite, [values as plain text][fx-plain] |
| Public suffix list | Built in, [both parts][cr-private] | Built in |

Chromium's [notes on compromised renderers][cr-compromised] state the aim: a page process that was taken over must not read or write another site's cookies, nor `HttpOnly` cookies of its own site.

How Chromium protects its key on Windows (DPAPI, and "App-Bound" since version 127) is in [`browser-data-import.md`](browser-data-import.md).

## 3. Forged requests between sites

**What `SameSite` says** ([5.6.7][r567], [5.8.3][r583], [8.8][r88]), for requests that open a page:

| Started by | `Strict` | `Lax` | Missing | `None` |
| --- | --- | --- | --- | --- |
| The person: typed address | Sent | Sent | Sent | Sent |
| A page of the same site, link or form | Sent | Sent | Sent | Sent |
| Another site's link, or its form with `GET` | No | Sent | Sent | Sent |
| Another site's form with `POST` | No | No | No. Chromium: sent for 2 minutes. Firefox: sent | **Sent** |

"Same site" means the same registrable domain, not the same origin. The method counts for each hop: after a `303` a `POST` becomes a `GET`. Every one of these answers may *set* cookies, whatever their `SameSite` ([5.7][r57] step 18).

**What our "address field only" rule adds.** Files of other sites never get cookies, so pictures, style sheets and later scripts cannot forge a signed-in request to another site. That is stricter than any large browser and is allowed: a browser may leave the header out ([5.8.1][r581]). It does nothing in the table above, where every request opens a page.

**What is left open, and who can close it:**

- Cookies with `SameSite=None`. Sites that receive sign-ins by a cross-site `POST` [have to use it][ms-samesite].
- A `GET` that changes something. Only the site can fix that.
- Signing the person in as the attacker. That forged `POST` needs no cookie at all.

**So the server has to be able to tell.** RFC 10025 calls `SameSite` [defence in depth][r881] and expects servers to check as well. They do it in three ways:

- A secret in the form. Nothing for us to do; it needs the session cookie.
- **`Origin`.** Fetch sends it with [every method but `GET` and `HEAD`][fetch-origin]. HTML [recommends checking it][html-csrf]. After a redirect through another origin it is [`null`][fetch-origin-null]. A browser that leaves it out either breaks sites that demand it or silently passes those that only check it when present.
- **`Sec-Fetch-Site`, `-Mode`, `-Dest`, `-User`** ([Fetch Metadata][fm]). `Sec-Fetch-Site` is `none` for a typed address, else `same-origin`, `same-site` or `cross-site` by all addresses of the redirect chain.

We send none of these today. They are true statements about the request, so they are no disguise as another browser.

**Do not copy Fetch's text about `SameSite`.** Its algorithm is wrong as written: [whatwg/fetch#1965][fetch-1965] (open) shows that it disagrees with all browsers and the public tests. RFC 10025 and the public tests are the ones to follow.

### Who started a request, for each of our ways in

A page process that was taken over can claim anything, so the browser must decide this from its own knowledge of the tab, never from a message. The first column is inferred from RFC 10025 and Fetch Metadata; the judgements marked * are ours, because no standard covers them.

| Way in | Counts as |
| --- | --- |
| Typed address, search suggestion, bookmark, history, Home | The person |
| Link, link in a new tab, both right-click entries, form | The page that holds it ([menus count as the page][fm-site]) |
| The button of the notice "this page wants to go on to ..." | The page*: it chose the address |
| Reload | [As the page was first opened][r885]. Otherwise a person's reload would undo the protection |
| Back, Forward, Try again, Duplicate, Reopen, restored session | As first opened*. The entry has to remember it |
| "Open in own engine" on a page of the system engine, a link handed over by another program | Another site*. The price is small: only `Strict` cookies stay behind |

## 4. `Domain` cookies and a site that is one exact origin

The ticket asks how `a.example` and `b.example` may share a cookie. Two hosts can do so only below one registrable domain, so this reads them as `a.example.com` and `b.example.com`.

**Two boundaries, not one.** Decision record 0010 says which *process* may hold which page. A cookie's scope says which *requests* carry it. They can differ without harm, because the cookie never enters the process. `a.example.com` and `b.example.com` may share a cookie while their pages stay in separate processes with separate connections and kept files. When scripts come, `document.cookie` will have to hand a shared cookie (without `HttpOnly`) to both.

**What sites do.** One `GET` each to 30 public pages on 2027-01-01, without signing in:

| Page | What it set |
| --- | --- |
| `github.com/login` | Session cookie for the exact host; `logged_in` and one more for `.github.com` |
| `en.wikipedia.org` | Three cookies for `.wikipedia.org` beside its own. Its [configuration][wmf] shares sign-in cookies across each family of wikis, and uses none for a wiki whose parent domain is not safe |
| `auth.wikimedia.org` (Wikipedia's sign-in) | One for `.wikimedia.org`. Another registrable domain than `wikipedia.org`, so it can set nothing for it: the wiki has to set its own cookies when the person comes back |
| `old.reddit.com/login` | Six, all for `.reddit.com`, **on a redirect**, among them `token_v2` and `csrf_token` |
| `stackoverflow.com`, `dropbox.com`, `sourceforge.net`, `archive.org` | Cookies for their own whole domain, from one host |
| `login.yahoo.com`, `login.microsoftonline.com` | `Domain` naming just the login host itself |
| `accounts.google.com`, `dropbox.com` | Cookies with `__Host-`, which may have no `Domain` |
| `openstreetmap.org/login` | Session cookie on a redirect to `/login?cookie_test=true`: without cookies on redirects it cannot work |
| `lobste.rs`, `pypi.org`, `bugzilla.mozilla.org`, `codeberg.org` | Only cookies for the exact host |

`gitlab.com` answered 403, and `amazon.com` and `id.atlassian.com` 202 (a check for programs), so they say nothing.

**If we accepted only cookies for one host:** sites whose sign-in lives on the same host should go on working. A login host that sets a cookie for its parent domain (`login.example.com` for `www.example.com`) would not: the person would seem signed out everywhere else. This is inferred; no sign-in was tried.

**If we accepted `Domain` without the list:** `evil.co.uk` could set a cookie for `co.uk`, which every other site there would then receive. The same holds for `github.io`, where each person has a host of their own. It lets a site follow people across others and plant a session.

**Redirects.** A sign-in often passes through several hosts, each of which opens as a page, if only for a moment. "The site in the address field" has to include each of them, or sign-ins at Wikipedia's kind of host fail. The price: a site can send people through a tracker's address, which then gets its own cookies. What other browsers do about that was not studied.

### The public suffix list

- Version of 2026-12-23: 10,638 rules, of them 6,953 for registries (`co.uk`) and 3,685 private (`github.io`, `gov.uk`'s `service.gov.uk`). Both parts count for cookies. 356 KB, or 151 KB without comments (45 KB with gzip).
- Licence [MPL 2.0][psl]. It "usually changes" a few times a week; 360 changes in 2026.
- RFC 10025 [asks for a current one][r89]. A stale list fails only for suffixes added since: sites below such a suffix could share a cookie. Public builds already stop opening websites after 60 days (decision record 0014), which limits the age.
- A name whose last part is not in the list counts as if that last part were a suffix.
- [Official tests][psl-tests] exist as plain data.

## 5. Encryption on disk

- [`CryptProtectData`][dpapi] encrypts for the Windows account, normally only on this computer, and adds a check against changes. Measured: a changed file was refused.
- It protects a stolen disk or a copied file, and other accounts. **It does not protect from a program that runs as the same person**, which can ask Windows in the same way. That holds for our login store too. Chromium's answer needs a service installed by an administrator.
- The locked-down network process [cannot use DPAPI for the person][npp] (measured in earlier research), so the jar could not live there without the browser handing over a key.

Measured on the owner's PC with .NET's wrapper around DPAPI, 15 runs each, medians:

| Size | Encrypt | Decrypt |
| --- | --- | --- |
| 200 bytes | 0.3 ms | 0.2 ms |
| 100 KiB | 6 ms | 6 ms |
| 600 KiB (3,000 cookies of 200 bytes) | 32 ms | 32 ms |
| 12 MiB (3,000 of the largest) | 687 ms | 659 ms |
| 3,000 cookies one by one | 765 ms | not measured |

Encrypting the whole file also hides *which* sites the person uses. Chromium leaves that readable. DPAPI adds about 230 bytes to each blob.

## 6. Rust libraries

Read on 2027-01-01 from crates.io and each project's source.

| Library | State | Covers | Leaves out |
| --- | --- | --- | --- |
| [`cookie`][cookie] 0.18.4 | 2026-12-11; one owner; needs `time`; no `unsafe` found. Already in our lock file through `wry` (0.18.3) | Reading and writing one cookie, for servers | No jar for browsers. Refuses cookies without a name. No size limits |
| [`cookie_store`][cookie-store] 0.22.1 | 2026-02-16; one owner; adds `cookie`, `time`, `idna`, `url`, `log`; no `unsafe` found | A browser's jar by RFC 6265; `Domain` with a list it is given | RFC 10025: `SameSite`, prefixes, sizes, numbers, eviction, 400 days. Order of sending |
| [`cookiejar`][cookiejar] 2.0.0 | First published 2026-11-23; 79 downloads in 90 days; one owner; no dependencies; forbids `unsafe` | Nearly all of RFC 10025 | Far too new to trust. Knows only a short list of common suffixes. Refuses cookies without a name |
| [`psl`][psl-crate] 2.1.284 | A new version whenever the list changes (409 so far), published by a robot; forbids `unsafe` | The list as 2.6 MB of generated code | Each update would need a record of ours |
| [`publicsuffix`][publicsuffix] 2.3.0 | 2024-11-14; one owner | Reads the list at run time | The list itself |
| Servo's [jar][servo-jar] | In Servo only, built on `cookie` | Prefixes, 400 days, a limit for each host, the list | Found no `SameSite` rule in its jar or its loader. Not published by itself |

- `reqwest_cookie_store`, `tower-cookies`, `biscotti` and others are wrappers or for servers.
- Advisories: two for `cookie`, both fixed; none for `cookie_store`, `psl` or `publicsuffix`.

**Tests we can use.** The old [`http-state`][http-state] suite is plain data (what a server sets, what must come back): 223 cases that need no scripts. It states no licence, and some cases predate RFC 10025. Servo's [copy of it][servo-tests] is under MPL 2.0. The [web-platform-tests][wpt] for cookies need scripts or a second window, so only their cases can be taken over by hand for now.

## 7. Where it fits in our code

- **Attach:** `request-rules/src/question.rs` writes each request, and every redirect makes a new one. That is the one place where the header belongs, hop by hop.
- **Read:** `Answer.headers` already brings every `Set-Cookie` to the browser as bytes, and nothing reads them. They have to be stored before the redirect is followed.
- **Hide:** a page process is told the address, encoding and packing of a page, not its headers. That stays. Its messages need no field for cookies.
- **Sizes:** a request may take 64 KiB in all, an answer's headers 64 KiB and 128 lines (`page-bridge/src/network/message.rs`). 180 full cookies would be 720 KiB, so numbers alone do not keep a request within its message. Servers refuse far less: [nginx][nginx] and [Apache][apache] take 8 KB a header unless told otherwise.
- **Kept files** (`request-rules/src/kept.rs`) assume that two requests for one address are alike. If files get cookies, that is no longer true.

**What gets worse once cookies exist**, for `SECURITY.md` and decision records 0008 and 0010:

- A network process that was taken over sees the cookies of every site used while it runs, and can plant others.
- A page process that was taken over holds a signed-in page, and can send its text out in the addresses of pictures. Record 0010 accepted that because nobody was signed in.
- Sites can recognise the person from visit to visit.

## Options and proposals

Each proposal is for the owner to decide.

**1. Where the jar lives.**
(a) In the browser process, as a pure package beside `request-rules`. (b) In the network process, as in Chromium.
**Proposal: (a).** The browser already decides everything about a request. In (b) a process that reads hostile bytes would hold every site's cookies at once, and it cannot use DPAPI.

**2. Which requests carry cookies.**
(a) Only requests for the page. (b) Also style sheets and pictures from the page's own exact origin. In both, never another origin's files, as the map says.
**Proposal: (b).** Otherwise a signed-in person's own pictures stay missing. Answers to such requests may set cookies too, because they may renew a session. Files asked for with cookies are not kept for reuse unless the answer's `Vary` and `Cache-Control` allow it, and clearing or a changed cookie drops them. A redirect to another origin sends and stores nothing.

**3. Redirects while a page opens.**
(a) Every hop counts as the site in the address field. (b) Only the last address does.
**Proposal: (a).** Sign-ins depend on it (section 4). Trackers that use it can be a later ticket.

**4. `Domain` cookies.**
(a) Refuse them or turn them into cookies for one host. (b) Accept them with the public suffix list. (c) Accept them with a rule of thumb.
**Proposal: (b).** The list is needed anyway for "same site": with the exact origin in its place, a form from `www.example.com` to `login.example.com` would lose its `Lax` cookies and the sign-in would fail. (c) is unsafe by design. Processes, connections and kept files stay with the exact origin.

**5. How the list is shipped.**
(a) The crate `psl`. (b) The official file in the repository, with its checksum and licence and a small reader of our own.
**Proposal: (b)**, updated with each release. It is data, so an update needs no library record, and the official tests check the reader.

**6. A missing `SameSite`.**
(a) `Lax`. (b) `Lax` with Chromium's 2 minutes for `POST`. (c) No protection, as in Firefox.
**Proposal: (a).** RFC 10025 calls the exception [temporary][r886]. If a site on the new list fails without it, that is the time to add it. Redirects through another site would not count against a request that the site itself started, as RFC 10025 and Chromium have it. Firefox is stricter.

**7. `Origin` and `Sec-Fetch-*`.**
**Proposal:** `Origin` on every `POST`, and the four `Sec-Fetch-*` headers on every request, pages and files alike. Both come in the same change as the first form that can be sent. A browser that sends forms without them is easier to attack than any other.

**8. Limits.**
**Proposal:** 4,096 bytes for name and value, 1,024 for an attribute, 400 days. For each registrable domain 180 cookies and 32 KiB; in all 3,000 cookies and 4 MiB. These byte limits are our own numbers. They keep a request within its message and the file quick to write. Counting by registrable domain stops one site from filling the jar with subdomains. What goes first is RFC 10025's order.

**9. Prefixes.**
**Proposal:** all four, as Chromium and Firefox do.

**10. On disk.**
(a) One file, encrypted whole. (b) SQLite with each value encrypted. (c) A random key under DPAPI, with AES for the file.
**Proposal: (a)**, like the login store: a temporary file, then a rename. Written at most every 30 seconds off the UI thread, and at exit. Unlike the login store, a damaged file is replaced by an empty jar after one notice, because cookies can be had again. Cookies without an expiry date are never written.

**11. What a "session" is.**
Our tabs come back at every start, but cookies without an expiry date do not. People will find some restored tabs signed out. Chromium and Firefox bring session cookies back together with the tabs (from knowledge, not checked in source here).
(a) The session ends when the last normal window of the profile closes. (b) Session cookies are kept for restored tabs as well.
**Proposal: (a)**, which is what the map already says, with this effect known.

**12. Library or our own.**
**Proposal:** our own jar, fuzzed like the other readers and tested with cases from `http-state` and the public tests. The rules are short. The libraries would leave the security parts to us anyway.

**13. Conditions this adds to the gate for cookies and form data.**
**Proposal:** tests that show: no cookie in any message to a page process; no cookie to another origin's file; no `Lax` or `Strict` cookie with a cross-site `POST`; reload keeps what the page was opened as; a claim by a page process about who started a request changes nothing; a cookie for a public suffix is refused; the file on disk shows neither names nor values; clearing empties memory and disk while a request is under way.

## Not proven

- No sign-in was tried anywhere. What breaks without `Domain` cookies is inferred from answers before signing in and from Wikimedia's configuration.
- The 30 pages were asked by a command-line program with a generic name. They may send a browser other cookies.
- That Chromium and Firefox bring session cookies back with restored tabs has no source here.
- How many sites rely on the 2-minute exception is unknown. Chromium's and Firefox's different defaults both work in practice.
- Firefox's and Chromium's settings are the defaults in source. Either can be changed from afar for a share of people.
- Safari was not studied.
- Whether cookies are wanted for pictures of the page's own origin on the sites of the new list is not known: the list does not exist yet.
- DPAPI was timed through .NET, not through our own code, and not on another PC.
- The libraries were read, not run.

[rfc]: https://www.rfc-editor.org/rfc/rfc10025
[rfc-info]: https://www.rfc-editor.org/info/rfc10025
[r511]: https://www.rfc-editor.org/rfc/rfc10025#section-5.1.1
[r513]: https://www.rfc-editor.org/rfc/rfc10025#section-5.1.3
[r514]: https://www.rfc-editor.org/rfc/rfc10025#section-5.1.4
[r52]: https://www.rfc-editor.org/rfc/rfc10025#section-5.2
[r53]: https://www.rfc-editor.org/rfc/rfc10025#section-5.3
[r54]: https://www.rfc-editor.org/rfc/rfc10025#section-5.4
[r55]: https://www.rfc-editor.org/rfc/rfc10025#section-5.5
[r56]: https://www.rfc-editor.org/rfc/rfc10025#section-5.6
[r567]: https://www.rfc-editor.org/rfc/rfc10025#section-5.6.7
[r57]: https://www.rfc-editor.org/rfc/rfc10025#section-5.7
[r581]: https://www.rfc-editor.org/rfc/rfc10025#section-5.8.1
[r583]: https://www.rfc-editor.org/rfc/rfc10025#section-5.8.3
[r61]: https://www.rfc-editor.org/rfc/rfc10025#section-6.1
[r85]: https://www.rfc-editor.org/rfc/rfc10025#section-8.5
[r86]: https://www.rfc-editor.org/rfc/rfc10025#section-8.6
[r88]: https://www.rfc-editor.org/rfc/rfc10025#section-8.8
[r881]: https://www.rfc-editor.org/rfc/rfc10025#section-8.8.1
[r885]: https://www.rfc-editor.org/rfc/rfc10025#section-8.8.5
[r886]: https://www.rfc-editor.org/rfc/rfc10025#section-8.8.6
[r89]: https://www.rfc-editor.org/rfc/rfc10025#section-8.9
[layered]: https://datatracker.ietf.org/doc/draft-ietf-httpbis-layered-cookies/02/
[layered-prefix]: https://datatracker.ietf.org/doc/html/draft-ietf-httpbis-layered-cookies-02#section-4.1.3.3
[cr-jar]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/README.md
[cr-prefix]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/cookie_util.cc#L333-L348
[cr-attach]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/url_request/url_request_http_job.cc#L811-L895
[cr-save]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/url_request/url_request_http_job.cc#L1035-L1110
[cr-strip]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/http/http_response_headers.cc#L449-L451
[cr-restricted]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/services/network/restricted_cookie_manager.cc#L1146-L1205
[cr-compromised]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/docs/security/compromised-renderers.md
[cr-limits]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/cookie_monster.cc#L224-L240
[cr-key]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/cookie_monster.cc#L2669-L2677
[cr-life]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/cookie_monster.cc#L135
[cr-2min]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/cookie_base.cc#L573-L590
[cr-chain]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/base/features.cc#L356-L360
[cr-flush]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/extras/sqlite/sqlite_persistent_cookie_store.cc#L344-L345
[cr-private]: https://github.com/chromium/chromium/blob/4379a8b4c8309bb4be2f14cb1154f758b2a98cb3/net/cookies/cookie_util.cc#L370-L379
[fx-service]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/cookie/CookieService.cpp
[fx-prefix]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/cookie/CookiePrefixes.cpp#L27-L60
[fx-strip]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/protocol/http/HttpChannelParent.cpp#L1297-L1300
[fx-strip-req]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/protocol/http/HttpChannelParent.cpp#L1341-L1346
[fx-httponly]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/cookie/CookieServiceParent.cpp#L95-L106
[fx-limits]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/cookie/CookieCommons.h#L54-L61
[fx-life]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/modules/libpref/init/StaticPrefList.yaml#L15312-L15315
[fx-lax]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/modules/libpref/init/StaticPrefList.yaml#L15411-L15414
[fx-foreign]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/cookie/CookieCommons.cpp#L702-L727
[fx-behaviour]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/browser/app/profile/firefox.js#L2888
[fx-plain]: https://github.com/mozilla-firefox/firefox/blob/d64069d9fc787342aee7c5169def12ac2adaeaf2/netwerk/cookie/CookiePersistentStorage.cpp#L2274-L2290
[fetch-origin]: https://github.com/whatwg/fetch/blob/a6bf6049c21a475a4eb11e747021201174f1d683/fetch.bs#L3700-L3750
[fetch-origin-null]: https://github.com/whatwg/fetch/blob/a6bf6049c21a475a4eb11e747021201174f1d683/fetch.bs#L2395-L2408
[fetch-1965]: https://github.com/whatwg/fetch/issues/1965
[html-csrf]: https://github.com/whatwg/html/blob/09c765153e099e156b66be085419cfd3e2afc6fa/source#L867-L879
[fm]: https://www.w3.org/TR/fetch-metadata/
[fm-site]: https://www.w3.org/TR/fetch-metadata/#directly-user-initiated
[ms-samesite]: https://learn.microsoft.com/en-us/entra/identity-platform/howto-handle-samesite-cookie-changes-chrome-browser
[wmf]: https://github.com/wikimedia/operations-mediawiki-config/blob/bdc5328e43ef047ec8518e1632be2169c9cfcc7b/wmf-config/InitialiseSettings.php#L5671-L5690
[psl]: https://publicsuffix.org/list/
[psl-tests]: https://github.com/publicsuffix/list/tree/main/tests
[dpapi]: https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata
[npp]: https://github.com/Niithursan/RustBrowser/blob/research/network-process-permissions/docs/research/engine-network-process-permissions.md
[cookie]: https://crates.io/crates/cookie/0.18.4
[cookie-store]: https://crates.io/crates/cookie_store/0.22.1
[cookiejar]: https://crates.io/crates/cookiejar/2.0.0
[psl-crate]: https://crates.io/crates/psl/2.1.284
[publicsuffix]: https://crates.io/crates/publicsuffix/2.3.0
[servo-jar]: https://github.com/servo/servo/blob/eaa3ce289de5797c8e9b0de52ac6ec72117abaf4/components/net/cookie.rs
[servo-tests]: https://github.com/servo/servo/blob/eaa3ce289de5797c8e9b0de52ac6ec72117abaf4/components/net/tests/cookie_http_state.rs
[http-state]: https://github.com/abarth/http-state
[wpt]: https://github.com/web-platform-tests/wpt/tree/2aa891eb3024f058cba64dd21b947b49320ecafd/cookies
[nginx]: https://nginx.org/en/docs/http/ngx_http_core_module.html#large_client_header_buffers
[apache]: https://httpd.apache.org/docs/2.4/mod/core.html#limitrequestfieldsize
