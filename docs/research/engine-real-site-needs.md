# What the listed sites need from the own engine with scripts off

Research for ticket #177 of map #176, done on 2026-12-21 against the engine on
`main` at `f244068`.

**Short answer.**

- All eight sites deliver their main text without scripts, and all accept a client that is not a well-known browser. No site has to leave the list.
- 6 of the 24 pages already keep their text layout with today's CSS. Nine missing features cover the other 18. In the order that unlocks most pages: `@media` by size, flexbox, variables, tables, old HTML layout attributes, viewport units, `gap`, grid, columns.
- `@media` by size comes first: 12 pages need it. Tables are second with 8 pages. Variables are needed by only 2 pages by this measure, but without them Rust blog posts are white text on white.
- Before any CSS: addresses must resolve by the URL standard (14 pages name style sheets by addresses starting with `/`, which the engine resolves wrongly today), and JPEG is needed for the pictures of Wikipedia and Project Gutenberg.
- Network: HTTP/1.1 with gzip over TLS 1.2 or 1.3 is enough for every page. HTTP/2 cannot be the only choice, because LWN does not offer it.
- Watch memory: one illustrated Gutenberg book is 25 MB to fetch and 439 MiB of decoded pictures, over the engine's 256 MiB picture limit.

Facts are marked **M** (measured here), **S** (sourced, with a link) or **E**
(estimated or judged).

## Pages looked at

Three pages for each site: the front page and two others.

| Site | Other pages |
| --- | --- |
| Wikipedia | `/wiki/Web_browser`, `/wiki/Japan` |
| Hacker News | `item?id=50991352` (267 comments), `item?id=50990663` (56 comments) |
| LWN | `/Articles/1094575/`, `/Articles/925371/` |
| Project Gutenberg | `/ebooks/1342` (book details), `/cache/epub/1342/pg1342-images.html` (the whole illustrated book) |
| GOV.UK | `/vat-rates`, `/income-tax-rates` |
| Rust blog | `/2026/11/12/Rust-1.100.0/`, `/2026/12/18/crates-io-api-crate-versions/` |
| lite.cnn.com | two articles of 2026-12-21 |
| danluu.com | `/slow-device/`, `/diseconomies-scale/` |

## Missing features, ranked by pages unlocked

**How it was counted (M).** Each saved page was shown in Edge 159 with scripts
off, at 1200 x 820 and scale 1, preferring light colours. Only rules that match
an element on the page and whose conditions hold were counted. Then one feature
at a time was taken away, as the engine would ignore it, and the text compared.
A page *needs* a feature when at least 10% of its text moves sideways by more
than 24 px, changes width by more than a quarter (and 40 px), appears or
disappears, or when at least 5% loses its contrast with the background.
"Used" counts pages with at least one matching rule or element.

"Unlocked" adds the features one after another, choosing each time the one that
completes most pages. A page is unlocked once everything it needs is there.

| Order | Feature | Pages that need it | Pages that use it | Pages unlocked so far | Who needs it | What reading loses without it |
| ---: | --- | ---: | ---: | ---: | --- | --- |
| 0 | (today) | | | 6 | lite.cnn.com (3), danluu.com posts (2), the Gutenberg book | |
| 1 | `@media` by size | 12 | 20 | 9 | Wikipedia, LWN, GOV.UK, Rust blog, all 3 pages each | The phone layout, or none. Text stays readable but lines are too wide and menus come first |
| 2 | Flexbox | 5 | 18 | 12 | Wikipedia, LWN, Gutenberg, GOV.UK and danluu.com front pages | Headers and lists fall into one column; danluu.com's dates run into its titles |
| 3 | Variables, `var()` | 2 | 16 | 14 | Rust blog posts | 72% and 90% of the text is invisible (white on white). Elsewhere mostly colours and spacing |
| 4 | Tables | 8 | 18 | 15 | Hacker News (3), Wikipedia articles (2), the Gutenberg details page, GOV.UK VAT rates, the Rust blog front page | Cells run together as one paragraph: data tables, infoboxes and post lists stop making sense |
| 5 | Old layout attributes (`bgcolor`, `width`, `align`, `valign`, `cellpadding`, `cellspacing`, `<font>`) | 3 | 8 | 18 | Hacker News (3) | Width, padding and colours. Only useful together with tables |
| 6 | Viewport units (`vw`, `vh`) | 2 | 8 | 19 | Gutenberg front and details pages | The page's width limit |
| 7 | `gap` | 4 | 9 | 20 | Wikipedia (3), Gutenberg front page | Part of flexbox and grid: build it with them |
| 8 | Grid | 3 | 8 | 23 | Wikipedia (3) | The article column beside its contents list; without it the parts stack |
| 9 | Columns (`column-count`, `column-width`) | 1 | 6 | 24 | GOV.UK VAT rates (footer links only) | Almost nothing. Can wait |

**Ranked by need alone:** `@media` by size 12, tables 8, flexbox 5, `gap` 4,
grid 3, old attributes 3, variables 2, viewport units 2, columns 1.

**Check (M):** with every other missing feature taken away at once, and only a
page's needed ones kept, 21 of 24 pages stay within the 10% limit. The three
others move 12% to 15% of their text (the Wikipedia main page, the GOV.UK front
page and income tax): many small features add up there. The nine features give
the right columns, not identical pages.

### What the text measure does not see

| Need | Pages | Matters for reading? |
| --- | ---: | --- |
| Addresses resolved by the URL standard (M) | 14 of 24 have a style sheet address starting with `/`: Wikipedia, LWN, GOV.UK and Rust blog (3 each), Gutenberg (2). Links and pictures use them too | Yes, first of all. `style::sheets::resolve` puts `/x` after the page's own folder, so these files would not be found |
| JPEG (M) | 5: Wikipedia main page and Japan, and all 3 Gutenberg pages (100 pictures in the book) | Yes, for the pictures |
| `<button>`, `<input>` and the like drawn or left out cleanly (M) | 12 show at least one | Little, as forms are out of scope. But an empty space or label should not look broken |
| SVG pictures (M) | 13: Wikipedia, Hacker News, GOV.UK, Rust blog (3 each) and the Gutenberg front page | Little: logos, icons, vote arrows |
| GIF (M) | 3 Hacker News pages; a transparent spacer whose width indents each reply | Yes in effect: draw the space without a missing-picture frame. The size is in the HTML, so no decoder is needed for that |
| WebP (M) | 3: the LWN logo only | No |

### Used widely, but little or no text moves

Taking away any one of these moved at most about 5% of any page's text (M).

- **Cheap and worth having early (E):** `calc()`, `min()`, `max()`, `clamp()` (11 pages, and more inside variables: GOV.UK, Wikipedia and lite.cnn.com keep `calc()` in variables); `overflow: auto` and `scroll` (11; wide tables and code); `overflow-wrap` and `word-break` (12); `@supports` (10); logical properties such as `margin-inline` (5); `border-radius` (15).
- **State selectors (M):** the engine drops a whole rule when any selector in its list is unknown, so `a, a:hover { ... }` is lost. 11 pages have such rules. Accepting `:hover`, `:focus`, `:active`, `:visited`, `:checked` and `:disabled` as valid and (mostly) never matching repairs them without building hover styles.
- **Colour preference (M):** LWN, the Rust blog and Wikipedia have rules for `prefers-color-scheme`, and danluu.com turns dark through `color-scheme`. The engine must choose one; light was assumed here.
- **Decoration:** shadows, transforms, gradients, masks, `background-size`, `position: sticky`, `border-image`, filters.
- **Hardly used:** `:has()` 4 pages, `:where()` 3, nesting 1, container rules 5, all without effect on the text. `@layer` was not found in a matching rule.

## What the engine shows today

The current engine drew all 24 pages without stopping or cutting any short.
Files were handed over under the addresses the engine worked out, so its wrong
addresses did not count against it. Loading and laying out took 5 to 141 ms and
drawing 1.5 to 33 ms, once each on the owner's PC (M). The first screen was
compared with Edge by eye (E):

| Site | First screen today |
| --- | --- |
| lite.cnn.com | Practically the same as Edge |
| danluu.com | Posts read well; the table in `/slow-device/` is lost |
| LWN | Text reads well, in the narrow layout |
| Gutenberg | The book reads well without its JPEG pictures; the front page's titles overlap |
| Wikipedia | Article text reads; header, contents list and infobox are broken |
| GOV.UK | Text reads; the VAT table is one run of words |
| Hacker News | Titles and comments can be read, centred, with no reply indentation |
| Rust blog | Front page list runs together; posts are invisible |

`Page::ignored` agrees with the survey. Named on most pages: `@media` features
20, `:hover` 20, `display: flex` 19, custom properties 17, `border-collapse` 17,
`border-radius` 16. It lists what style sheets contain, not what matters, and
stops at 200 entries (reached by Wikipedia's Japan page and GOV.UK).

## Picture formats, fonts, encodings and scripts of the world

- **Pictures (M):** PNG, JPEG, SVG, GIF and WebP arrived. No AVIF. The client sent `Accept: */*`; a server may send WebP or AVIF to a client that asks for it.
- **Web fonts (M):** GOV.UK (2 files) and the Rust blog (3), all WOFF2. lite.cnn.com names four, which all answer 404. None carries text or icons that the page needs, so reading works without web fonts; line breaks differ.
- **Encoding (M):** every page is UTF-8. The Gutenberg front page does not say so in its HTTP header; Edge still found UTF-8.
- **Scripts of the world (M):** the text is Latin, except on Wikipedia. The shipped Liberation fonts lack 173 of 108,670 characters in Japan (Japanese) and 79 of 7,476 on the main page (65 different ones: Armenian, Arabic, Bengali, Thai and others, mostly names of languages). Elsewhere at most 11 characters, all symbols or emoji. Empty boxes do not stop any English reading task.
- **Right to left (M):** no page or part is marked `dir="rtl"`; only names of languages on Wikipedia's main page are.
- **Quirks mode (M):** the 3 Hacker News pages and danluu.com's front page have no doctype.

## Requests and bytes

Everything a browser with scripts off fetches for each page, without the icon
for the tab (M). Bytes are as sent, compressed. "Other sites" means another
registered domain.

| Page | Requests | Hosts | Other sites | KB sent | KB unpacked | HTML, KB unpacked |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| Wikipedia, main page | 32 | 3 | wikimedia.org | 446 | 852 | 256 |
| Wikipedia, Web browser | 26 | 4 | wikimedia.org | 292 | 864 | 412 |
| Wikipedia, Japan | 88 | 4 | wikimedia.org | 1,494 | 3,115 | 1,779 |
| Hacker News, front | 5 | 1 | none | 10 | 40 | 32 |
| Hacker News, items | 5 | 1 | none | 17 and 69 | 89 and 420 | 81 and 412 |
| LWN | 4 | 2 | none | 22 to 58 | 54 to 247 | 30 to 223 |
| Gutenberg, front | 31 | 1 | none | 459 | 536 | 30 |
| Gutenberg, details | 8 | 1 | none | 228 | 313 | 25 |
| Gutenberg, book | 165 | 1 | none | 25,332 | 25,241 | 833 |
| GOV.UK | 5 to 11 | 1 | none | 136 to 150 | 555 to 589 | 63 to 86 |
| Rust blog | 17 | 1 | none | 95 to 103 | 181 to 265 | 14 to 98 |
| lite.cnn.com | 5 (4 are missing fonts) | 1 | none | 38 to 68 | 252 to 588 | 252 to 588 |
| danluu.com | 1 | 1 | none | 8 to 140 | 22 to 393 | 22 to 393 |

- Only Wikipedia uses another site, and it is Wikimedia's own.
- One Wikipedia request is an invisible 1 x 1 picture inside `<noscript>` that leads through a redirect to `auth.wikimedia.org`, to sign readers in. It does nothing without cookies.
- **Pictures marked `loading="lazy"` are fetched at once when scripts are off.** The HTML standard asks for this so that sites cannot track scrolling ([lazy loading](https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-loading-attributes)) (S). 70 of the 74 pictures in Japan are marked so (M).
- **Picture memory (M):** the book's 164 pictures, none marked lazy, need 439 MiB at 4 bytes a pixel in full size, but about 81 MiB at the size shown at scale 1. Japan needs 8.5 MiB; every other page less than 6.

## Protocols, compression and unknown clients

Measured with the client name `GenericReader/1.0` and no contact details (M).
HTTP/3 is what the server advertises in `Alt-Svc`; it was not tried.

| Host | TLS | HTTP/1.1 | HTTP/2 | HTTP/3 advertised | gzip | Brotli | zstd |
| --- | --- | --- | --- | --- | --- | --- | --- |
| en.wikipedia.org | 1.2, 1.3 | yes | yes | no | yes | no | no |
| news.ycombinator.com | 1.2, 1.3 | yes | yes | no | yes | not known | not known |
| lwn.net | 1.2, 1.3 | yes | **no** | no | yes | no | no |
| www.gutenberg.org | 1.2, 1.3 | yes | yes | yes | yes | yes | no |
| www.gov.uk | 1.2, 1.3 | yes | yes | yes | yes | yes | no |
| blog.rust-lang.org | 1.2, 1.3 | yes | yes | no | yes | no | no |
| lite.cnn.com | 1.2, 1.3 | yes | yes | yes | yes | yes | no |
| danluu.com | 1.2, 1.3 | yes | yes | yes | yes | yes | yes |

- "Yes" for HTTP/2 means it was agreed on and answered a request. Hacker News refuses `HEAD` (405) over it, so its page itself was not fetched that way; its Brotli and zstd could not be tested for the same reason.
- The six sites asked for `http://` (Wikipedia, Hacker News, LWN, GOV.UK, the Rust blog, danluu.com) answered with a redirect to HTTPS.
- **Unknown clients:** every page came with status 200, except two LWN articles for subscribers. Without any client name, Wikipedia and its picture host answer 403; the others answer as usual.
- Wikimedia's [policy](https://foundation.wikimedia.org/wiki/Policy:Wikimedia_Foundation_User-Agent_Policy) requires a client name, and warns that generic ones may get 403 and that a script posing as a browser is assumed malicious (S). So the own engine needs an honest, specific name.
- **Too many at once:** with three requests at a time, one of Wikimedia's pictures answered 429 with `Retry-After: 1`. The engine needs a small limit per host and one later retry.

## Is the text there without scripts?

Yes, on all 24 pages (M). No site has to leave the list, so no replacement is
needed. Three notes:

- **LWN:** new articles are for subscribers, and [open to everyone a week later](https://lwn.net/op/FAQ.lwn) (S). Two recent ones answered 403 with "Subscription required" (M). As signing in is out of scope, its reading task should name an article older than a week.
- **Project Gutenberg** says its site is [for human users only](https://www.gutenberg.org/policy/robot_access.html) and may block addresses that look automated (S). Automated tests must use saved copies. Hacker News asks robots for 30 seconds between requests (`robots.txt`) (S). Saved copies are best for every site, as front pages also change by the hour.
- **The illustrated book** is an extreme page. Keep it as the memory test, and use a book without pictures or one chapter for the ordinary reading task (E).

If a spare site is ever wanted, `sqlite.org` and `text.npr.org` look suitable (E); neither was looked at.

## Suggested order of work (E)

1. URL standard addresses, state selectors that never match, `@media` by size, variables with `calc()`. Small changes, and they repair colours and layout choice on most pages.
2. Tables with the old HTML attributes: Hacker News, infoboxes, data tables.
3. Flexbox with `gap`, and viewport units.
4. JPEG, with pictures decoded to about the size shown and dropped when far from the screen.
5. Grid with `gap`: only Wikipedia needs it, but it is all three of its pages.
6. The rest: SVG logos, `overflow: auto`, `overflow-wrap`, `border-radius`, `@supports`.

## Not verified

- One window size, one scale, one day. Phone-sized windows and dark colours were not measured.
- Three pages do not stand for a whole site. Wikipedia pages with formulas, right-to-left languages, or its other language editions were not looked at.
- The effects were measured in Edge by removing rules, not by building the features. When a page repeats a property (an old value, then a new one), Edge keeps only the last, so the engine may do slightly better than shown.
- The measure looks at text position and contrast only, not at overlaps, pictures or how nice a page looks. The 10% limit is a choice. Another limit would change the counts for features near it: `gap` on Wikipedia's main page (14%), flexbox on GOV.UK's front page (12%), tables (14%) and columns (11%) on VAT rates.
- The Japan page moved by 2.4% when nothing was changed, so its small values are noise.
- One Wikipedia picture (429) was missing from the measurements.
- Whether servers send something else to a client named like Edge, limit by speed over a longer time, or block other networks.
- HTTP/3 was not tried, and nothing is known about certificate details or resuming connections.
- The engine's memory use on these pages was not measured, only the size of the decoded pictures.
- The quirks mode rules that Hacker News and danluu.com's front page rely on.

## How it was done

- 365 files (28 MB) were fetched once each with curl over HTTP/1.1, at most three at a time per host, following only what Edge asked for with scripts off. A few extra `HEAD` requests and connections tested protocols and compression. Page scripts never ran.
- Edge was cut off from the network and given the saved files. The survey ran through its DevTools connection.
- The engine drew the pages through its public API (`Page::load`, `draw`, `ignored`, `missing_files`) from a small program outside the repository.
- The saved pages and scripts are not in the repository: the pages belong to their sites.
