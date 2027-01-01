# What sites need for forms and signing in with scripts off

Research for ticket #359 of map #358 (milestone 3), done on 2027-01-01 against
the engine on `main` at `3dc7995`.

**Short answer.**

- Enough well-known sites still offer search, forms and a username-and-password sign-in in plain HTML. Suggested list: **GOV.UK, DuckDuckGo's HTML version, Debian Packages and Wikipedia's search** for forms, and **Hacker News, LWN, the Arch Linux forums and SourceHut** for signing in. Spares: the SQLite forum, the Arch User Repository (AUR), Gentoo's Bugzilla, the FreeBSD forums.
- No sign-in was tried, so for every site what happens after the password is sent is unproven. Only the owner's throwaway account can show it.
- The engine draws form controls but none of them does anything yet, and it can only send `GET` without cookies. Besides typing, `POST` and cookies, four things are easy to miss:
  1. **`Referer`.** The software of the AUR refuses to sign in without it, and that of the Arch and SQLite forums refuses a post or a change of settings. It has to carry the full address of the page within one site.
  2. **`Origin` and `Sec-Fetch-Site`.** Django accepts `Origin` in place of `Referer`. New applications made with the next version of Rails, which is not released yet, will refuse forms from a client that does not send `Sec-Fetch-Site`, unless they choose otherwise.
  3. **Pages that forward by themselves.** The Arch forums' software can answer a correct password with a page that forwards. Our tabs ask before they follow one, which would interrupt signing in.
  4. **State that restyles the page.** GOV.UK hides its real radio buttons and draws its own with `:checked`.
- **Turned away as an unknown client:** Cloudflare or a similar check stopped 7 of the sites tried. That changes over time and with the network, so any listed site can be lost.
- Wikipedia's sign-in leads over a second host, `auth.wikimedia.org`, and back. It is possible under the map's cookie rule on paper, but it is the hardest one here.

Facts are marked **M** (seen here on 2027-01-01), **S** (from a source, with a
link) or **E** (judged or inferred).

## The sites

"Form at the same site" means that the form is sent to the same exact origin as
the page (decision record 0010). "Cookies" are those set by merely opening the
page. Every page marked M answered `GenericReader/1.0` with status 200 unless the
table says otherwise.

### Sites that fit

| Site | What was looked at | Form and controls | Sent how | Cookies and tokens | Unknown client, CAPTCHA |
| --- | --- | --- | --- | --- | --- |
| GOV.UK | Front page, [holiday calculator](https://www.gov.uk/calculate-your-holiday-entitlement/y), [news filter](https://www.gov.uk/search/news-and-communications) (M) | Search field; radio buttons; on the filter page lists, text fields and a great many tick boxes | `GET`, same site. An answer leads by a redirect to an address such as `/y/regular` ([source](https://github.com/alphagov/smart-answers/blob/56eaa602275cbc1ddf4795ab2d6315d222938879/app/controllers/smart_answers_controller.rb)) (S) | None | Accepted. No CAPTCHA seen |
| DuckDuckGo HTML | [`html.duckduckgo.com/html/`](https://html.duckduckgo.com/html/), one search by `GET` (M) | Text field, button, two lists (region and time) | The form uses `POST`, same site; the same search by `GET` worked. "Next" is a `POST` form with 9 hidden fields | None. One long hidden value for the next page | Accepted, no check on one search. No script on the page |
| Debian Packages | [Search page](https://packages.debian.org/index), one result page (M) | Text, radio buttons, a tick box, lists, `reset` | `GET`, same site | None | Accepted |
| Wikipedia, search only | Main page (M). The search itself is closed to robots | Search field, a hidden field, a button without a name | `GET` to `/w/index.php`, same site | 6 cookies on the first page, 3 of them with `Domain=.wikipedia.org`, 2 with `SameSite=None` | Accepted |
| Hacker News | Front page, an item page (M). `/login` is closed to robots: **not seen** | Item page: text area, button, hidden `parent`, `goto`, `hmac` | Comment by `POST`, same site. The search field leads to `hn.algolia.com`, which says it needs scripts (M) | None while signed out. `Referrer-Policy: origin` | Accepted. The moderator wrote that [logins sometimes get a CAPTCHA](https://news.ycombinator.com/item?id=34313452) while the site is under attack (S, 2023) |
| LWN | [`/Login/`](https://lwn.net/Login/) (M). `/Search` is closed to robots | `uname`, `pword`, hidden `target`, a named button. Also in the head of the front page (saved copy) | `POST`, same site | None, and no token in the form | Accepted. No CAPTCHA on the page |
| Arch Linux forums | [Sign-in](https://bbs.archlinux.org/login.php), index, one forum (M) | Text, password, tick box, 3 hidden fields, a named button; a "Jump to" list with groups | `POST`, same site. The list uses `GET` | None on opening. Token in the form, made from the visitor's network address. Signing in checks only the token; **posting and changing the profile need a `Referer` with the address of the form's page** ([FluxBB source](https://github.com/fluxbb/fluxbb/blob/5a2f95a34ef426f2b12103a32d5d4ba24a14391a/include/functions.php)) (S) | Accepted. No CAPTCHA on sign-in |
| SourceHut | [`meta.sr.ht/login`](https://meta.sr.ht/login), `/register` (M) | Text and password, both `required`, 2 hidden fields, a button. Registering has two buttons with the same name and different values | `POST`, same site | `session`, `HttpOnly`, `Path=/`, **without** `Secure` or `SameSite`; token of 128 letters in the form | Accepted. No script on the page |
| SQLite forum (spare) | [Sign-in](https://sqlite.org/forum/login), forum page (M) | Text, password, tick box, 3 named buttons, hidden fields | `POST`, same site | None on opening. Posting needs the token **and** `Referer` ([Fossil source](https://github.com/drhsqlite/fossil-mirror/blob/9ede6c2019a0d10f5481ebf808819ee98bcbd67e/src/cgi.c)) (S) | Accepted. Anonymous visitors copy a code drawn with letters, a CAPTCHA that needs neither pictures nor scripts |
| AUR (spare) | [Sign-in](https://aur.archlinux.org/login), front page, `/register` (M) | Text, password, tick box, a list of languages, hidden fields | `POST`, same site, then a 303 redirect ([source](https://github.com/archlinux/aurweb/blob/646a5631455d1b0949d4cbf471d6a83e9e0e6795/aurweb/routers/auth.py)) (S) | `AURSID` and `AURREMEMBER`, `SameSite=Lax`; session or long-lived by the tick box (S). **Sign-in fails without a `Referer` that starts with the sign-in page's address** (S) | Sign-in page accepted; **`/register` answered with Anubis, a check that needs scripts** (M) |
| Gentoo Bugzilla (spare) | [Front page](https://bugs.gentoo.org/) (M) | `email` and password fields; search field | Search by `GET`, sign-in by `POST`, same site | `Bugzilla_login_request_cookie`, `HttpOnly`. [Upstream's code](https://github.com/bugzilla/bugzilla/blob/880addce446b32291bea62954e1cd5cb68ae0ed1/Bugzilla/Auth/Login/CGI.pm) wants a token with that cookie, or else a `Referer` (S). On this first visit the token field was empty (M), so there `Referer` would decide (E) | Accepted |
| FreeBSD forums, XenForo (spare) | [Sign-in](https://forums.freebsd.org/login/), [search](https://forums.freebsd.org/search/) (M) | Text, password, tick boxes, date fields, hidden fields, a named button | Both by `POST`, same site | `xf_csrf` with `Secure`, `xf_session` with `Secure` and `HttpOnly`, neither with `SameSite`; token in the form | Accepted. Says that scripts make it better. No CAPTCHA seen |

### Sites that do not fit, or only partly

| Site | Why |
| --- | --- |
| Wikipedia, signing in | `Special:UserLogin` is closed to robots: not seen. By the [source of its sign-in](https://github.com/wikimedia/mediawiki-extensions-CentralAuth/blob/54d3ca284aa65f9fbc471171c8a35e687399532a/includes/CentralAuthRedirectingPrimaryAuthenticationProvider.php), the wiki stores a secret in its own session, sends the person to a shared domain, and checks the secret on return (S). That domain being `auth.wikimedia.org` is from the milestone 2 research, not seen here as a sign-in page. The front page names hCaptcha for some edits (M) |
| Project Gutenberg | Only for people, so looked at only in the copies saved on 2026-12-26 (M). The search is a plain `GET` form and would do. There is no account; the other form on the page leads to PayPal |
| GitHub | The [sign-in form](https://github.com/login) is plain HTML with a token, a hidden time and a trap field (M). Cookies with `SameSite=Lax`, two with `Domain=.github.com`. 29 style sheets; most pages behind it lean on scripts (E). The page varies by `Sec-Fetch-Site` (M) |
| arXiv | [Sign-in](https://arxiv.org/login) is a plain `POST` with a token and a cookie with `Secure`, `HttpOnly`, `SameSite=Lax` (M). An account is for authors, so there is little to do with a throwaway one (E) |
| MetaFilter | Sign-in sits on `login.metafilter.com` and sets cookies with `Domain=.metafilter.com` (M). Needs cookies shared between hosts |
| Stack Overflow | Plain form with email and password, but 35 scripts, Google sign-in beside it, and cookies with `SameSite=None` (M). `robots.txt` itself answered 418 |
| WordPress.org | The form loads reCAPTCHA (M) |
| Neocities | Plain form (M), but a CAPTCHA after failures and a code sent by email each time ([source](https://github.com/neocities/neocities/blob/90478bca9a04e94a718f425b167b3329f4546783/app/signin.rb)) (S) |
| The Old Reader, Feedbin, NewsBlur, Mastodon | Plain sign-in forms (M), but what comes after is built with scripts (E) |
| Lobsters | `robots.txt` closes everything to unknown robots: not seen. The [source](https://github.com/lobsters/lobsters/tree/063b69dc91edf66da24bd0520cd831c3d27b51ea) has a plain form and a `SameSite=Lax` cookie (S), but by general knowledge an account needs an invitation (E) |
| Marginalia, Wiby, Mojeek | Search by `GET` in plain HTML (M). Good spares for DuckDuckGo. Marginalia's style sheet leans on `:has()` and `:checked` |
| weather.gov, RFC Editor | Search goes to another host (`search.usa.gov`, `forecast.weather.gov`), or to an interface for programs (M) |

**Turned away (M).** A page that needs scripts to go on, or a refusal, came from
Dreamwidth (Bunny Shield), the IETF Datatracker, Bear Blog, phpBB.com,
LinuxQuestions and LibraryThing (Cloudflare), and Archive of Our Own (429 on the
first request). The Debian user forums show Anubis too, but with a link "Click to
continue" for visitors without scripts. It was not followed.

**Not looked at because of `robots.txt` (M):** old Reddit, Pinboard, Mozilla's
Bugzilla, Craigslist, and the sign-in pages of Tildes, Open Library,
OpenStreetMap, Codeberg, MusicBrainz, PyPI, PostgreSQL, Savannah, SourceForge,
the Gentoo forums and the Arch wiki. These rules are for robots. They do not stop
a person who uses our browser.

**GOV.UK One Login** refuses to open on its own: one has to come from a service
(M). It is not a candidate.

## What the sites need, and what our engine lacks

The engine's side was judged by reading its source, not by running it.
`engine/src/controls.rs` calls its controls "plain boxes that do nothing", and
`request-rules/src/exchange.rs` knows only "one `GET` over HTTPS".

| Need | Who needs it | Today |
| --- | --- | --- |
| Type, move the caret, mark and paste in text, search, email, password fields and text areas | All | Missing |
| Tick boxes, radio groups, lists to open and choose from, groups in lists, `reset` | Debian, GOV.UK, DuckDuckGo, both Arch sites | Drawn, never changed |
| A click on a `<label>` works its control | GOV.UK, the Arch forums, LWN | Missing |
| A control with `opacity: 0` still takes the click | GOV.UK's radio buttons ([style sheet](https://www.gov.uk/calculate-your-holiday-entitlement/y)) (M) | Has to be made so |
| Change in a control restyles the page: `:checked + label`, `:disabled` | GOV.UK, Marginalia (M) | `:checked` goes by the HTML attribute only |
| `:focus`, `:focus-within`, `:focus-visible`, `outline` | Nearly all, to show where typing goes | Accepted, never match |
| Send a form by `GET` and `POST`, `application/x-www-form-urlencoded`; Enter sends it; the pressed button's name and value count | All. Two SourceHut buttons and three SQLite ones differ only by that (M) | Missing |
| `multipart/form-data` | None of the sign-in and search forms seen | Not needed for this list |
| 303 and 302 after `POST` turn into `GET`; 307 and 308 send the form again | AUR (303), others likely (E) | Redirects are followed, but only for `GET` |
| Cookies set on any answer, redirects included, and sent with the next request | All sites with signing in | Missing |
| `Referer`, with the full address inside one site and only the origin for others, and the page's policy from header and `<meta>` | AUR, FluxBB (Arch forums), Fossil (SQLite), Bugzilla, Django | Not sent |
| `Origin` on `POST` | Django, Rails | Not sent |
| `Sec-Fetch-Site` and its companions | New Rails sites | Not sent |
| `required` checked before sending | SourceHut, AUR, Bugzilla | Missing. Servers have to check too, so it can wait (E) |
| Opening text of `<select>` lists in many scripts of the world | AUR's list of languages (M) | Shipped fonts lack Arabic and others: empty boxes |
| SVG | Icons and logos only (M) | Missing, not needed for a task |

**CSS:** nothing was found that stops a task on the eight suggested sites except
the two GOV.UK points above (E, by searching the style sheets, without drawing
the pages). `:has()` appears twice in DuckDuckGo's sheet. LWN's and SourceHut's
sheets were not fetched this time. LWN is among the saved pages that already
pass.

### Headers that protect forms

- The Fetch standard sends [`Origin`](https://fetch.spec.whatwg.org/#origin-header) with every request that is not `GET` or `HEAD`, as `null` when the page's policy is `no-referrer` (S).
- Without a policy of its own, a page has [`strict-origin-when-cross-origin`](https://w3c.github.io/webappsec-referrer-policy/#default-referrer-policy): the full address within the same origin, only the origin to others (S).
- **Django** checks `Origin` if it is there, and otherwise refuses a secure `POST` [without `Referer`](https://github.com/django/django/blob/de3886e0126ca7eaec894471dce073b23ca791a0/django/middleware/csrf.py) (S).
- **Rails** on its development branch (8.2 alpha) has the strategy `header_only`, which an application gets [with the defaults of 8.2](https://github.com/rails/rails/blob/75b4c54308819233d7cc917e717e1a8d88c6931e/railties/lib/rails/application/configuration.rb#L370): a form [without a valid `Sec-Fetch-Site`](https://github.com/rails/rails/blob/75b4c54308819233d7cc917e717e1a8d88c6931e/actionpack/lib/action_controller/metal/request_forgery_protection.rb) is refused, token or not. The older strategy falls back to the token (S). Applications that keep older defaults keep the token. None of the suggested sites is known to use the new one.
- [`Sec-Fetch-Site`](https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-site-header) is `none` for a typed address, and goes by every address in a chain of redirects (S). Telling `same-site` from `cross-site` needs the list of public suffixes, which decision record 0010 chose not to ship.

Sending these headers is not pretending to be another browser: they say what
really happened. A wrong value would weaken the sites' protection, so the
browser has to write them, never the page process (E). Today `SECURITY.md` promises "no
referring page" and "no cookies", so that row of its threat list has to change too.

### Cookies

- `SameSite` was `Lax`, `None` or missing. Missing counts as `Lax` in the [new cookie standard](https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html) (S).
- `Domain` was seen on Wikipedia, GitHub, arXiv, MetaFilter, WordPress.org and Stack Overflow (M). Of the eight suggested sites only Wikipedia was seen to use it, and its search should need no cookie (E). So nothing seen speaks against keeping cookies for one exact host. But no cookie of a finished sign-in was seen on any site, and FluxBB, for one, takes its `Domain` from the forum's settings (S).
- The same standard asks for at least 50 cookies for a domain and 3,000 in all, 4,096 bytes for name and value, and a life of at most 400 days (S). FluxBB, the AUR and Bugzilla choose between session and long-lived cookies by their settings or a tick box (S).

### A sign-in that forwards by itself

FluxBB answers a correct password with a cookie and then either a redirect or,
if the forum sets a delay, a page with `<meta http-equiv="refresh">`. A new
installation has [a delay of 1 second](https://github.com/fluxbb/fluxbb/blob/5a2f95a34ef426f2b12103a32d5d4ba24a14391a/install.php#L1512) (S). Which
of the two the Arch forums do is **not known**, and they may run changed code.
Since #227 our tabs give a notice with a button for such a page. Signing in would
still work, with one press more.

## Suggested list and tasks

Tasks change nothing that others see. Every sign-in uses a throwaway account
that the owner makes in the system engine first.

| Site | Tasks | What it covers |
| --- | --- | --- |
| GOV.UK | Search from the front page. Answer the holiday calculator to its end and go back one question. Filter the news by a word and a tick box | `GET`, radio buttons and labels, redirects, Back |
| DuckDuckGo HTML | Search, open the second page of results, change the region | `POST` without cookies, lists, Back to a sent form |
| Debian Packages | Look for a package in another section, by exact name | Tick box, radio buttons, lists, `reset` |
| Wikipedia | Search for a title, and for words that are no title | `GET` and redirect; cookies that are never needed |
| Hacker News | Sign in, change the "about" text in one's own profile, sign out | Cookie, text area, `POST` |
| LWN | Sign in from the field in the head of a page and come back to it, change a display setting, sign out | `POST` without a token, hidden target |
| Arch Linux forums | Sign in with and without "each time", close and reopen the browser, jump to a forum by the list, change a line of one's own profile, sign out | Token, session and kept cookies, `Referer`, forwarding |
| SourceHut | Sign in, edit one's own profile, sign out | Token tied to a cookie, several buttons |

If one falls away: the SQLite forum (sign in, write a post and only preview it)
covers text areas and `Referer`. The AUR (sign in, sign out) is the strictest
about `Referer`: it is the only one seen whose sign-in itself depends on it.

Six would do: GOV.UK, DuckDuckGo, Debian, LWN, the Arch forums and SourceHut.
Hacker News is the best known, but its sign-in page was not seen and may ask for
a CAPTCHA on a bad day. Wikipedia adds little beyond GOV.UK.

## Not verified

- **Everything after sending a sign-in:** redirects, the names and attributes of session cookies, CAPTCHAs after a wrong password, limits on tries, and whether the pages behind it work without scripts. Where a source is cited, the live site may run another version or other settings.
- Whether cookies for one exact host are enough on the four sites for signing in, and whether the Arch forums still check `Referer` as FluxBB does.
- Hacker News's sign-in page, and the search pages of GOV.UK (`/search/all`), Wikipedia and LWN: closed to robots, so not fetched. Their fields are known only from the forms that lead there.
- Whether the tasks in an account exist as written (profile text, display settings). They come from general knowledge of these sites.
- Whether making an account there needs a CAPTCHA, a fee or a wait. SourceHut's register page offers to go on with or without paying (M).
- DuckDuckGo's `POST` was not sent, and one search says nothing about limits after many.
- The sites were asked by `curl` as `GenericReader/1.0`, from one home network on one day. Our engine has another name and another TLS library, and a guard may judge both.
- No page was drawn with the engine, and no style sheet was measured, only searched.

## How it was done

- Each host's `robots.txt` was read first and followed for that name, with at least 5 seconds between requests to one host and more where it asks for it (Hacker News 30, arXiv 15). Only `GET` was used. The searches sent were "rust language", "rust" or "curl" at DuckDuckGo, Debian, Wiby and Hacker News's search page, and one question to Hacker News's public search interface. No form was sent otherwise, no account made and nothing signed in.
- LWN's `robots.txt` closes the site to several AI crawlers by name, and SourceHut's asks that nothing there feed a machine learning model. This look was a single visit for a person's question under another name, but it was made with an AI agent. After these lines were noticed no further page of either was fetched: one page had been read at LWN and four at SourceHut.
- Source code was read from public GitHub repositories at the commits in the links. Standards were read at their own addresses the same day.
- Fetched pages are not in the repository.
