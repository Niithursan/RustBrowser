# Changelog

## Unreleased

- **Settings says what clearing closes:** the text about Clear browsing data, and the question before it, said that the profile's other windows stay open. They close, as they did before; private windows stay open.
- **Pages cannot learn the name of your Windows account (Windows, development builds):** the locked-down process that shows a page in the own engine held paths with that name in its memory, where a page that took the process over could have read it. Its program now runs from a folder outside your user folder, and the browser erases what Windows itself leaves there before the process runs. No public release has the own engine.
- **Tighter lockdown of the own engine's processes (Windows, development builds):** the page process and the network process can no longer make code while they run, load libraries from other computers or from files that programs with low rights can write, or have code added to them through Windows' old extension points. Like the rest of the lockdown, each of these is read back from Windows before the process runs, and nothing opens without it. Withdrawn certificates are still noticed.
- **Certificates and answers are read more strictly (Windows, development builds):** the own engine refuses a certificate that does not list the site's name, and one that has an internet address written as a name; Windows alone accepts both. A certificate whose check is still going on after the 30 seconds for an answer now counts as a bad one, so its page no longer offers Open in system engine. After an answer that gives its length in two ways the connection is not used again.
- **Style sheets used again and again are read once (development builds):** a page that uses the same style sheet more than once has it read once, however often it links to or imports it. A sheet of 900 KB linked 256 times takes 57 MiB and 0.9 seconds instead of 298 MiB and 16 seconds (measured in a debug build), and no longer takes the room of the page's other rules. Style sheets may import each other to any depth. A rule with more than 100,000 selectors is left out as before, now with the notice that the page is too large.
- **Stop always ends loading in the own engine (Windows, development builds):** a page that still shows nothing 5 seconds after Stop is given up, and the tab returns to the page before if there is one. A page that shows but never finishes stops loading then too, and stays as it is. The browser now also ends a request itself when the process that fetches says nothing about it for 45 seconds. Until now a tab whose page process never said that it was done went on loading until it was reloaded or closed. A server that sends so little that nothing can be shown of it for 45 seconds is given up too. Loading without Stop still has no limit on its time, and `SECURITY.md` says why.
- **Pages that change their title without end (Windows):** such a page no longer keeps the toolbar and the session file busy. However often titles change, the toolbar is told of them about 4 times a second and the session is saved for them at most once in 5 seconds. The last title is still shown and saved, also when the browser is closed in between. After a crash, titles of the last 5 seconds can be missing.
- **Pictures made to keep the own engine busy (development builds):** a JPEG file of 3 KB could ask for over 6 seconds of work, and a page that shows one picture at 3,000 sizes took over a minute for each scroll step. What all scans of a JPEG file go through together now has a limit, checked before the file is decoded, that ordinary pictures stay within, except some progressive ones of over 40 megapixels with four colours; a file past it shows as missing. Many such files no longer decode in one step. One drawing scales pictures well up to 256 million pixels read and made, and the others by their nearest pixels, which ordinary pages do not reach.
- **Own engine milestone 2 measured (development):** `docs/engine-milestones.md` now has what the own engine reaches on the 24 saved pages of real sites, in layout, reading tasks, memory and speed, beside the system engine. The owner judged the eight live sites by the list in `validation/ENGINE_MILESTONE_2.md` on 2026-12-31, and all pass.
- **Websites in the own engine (Windows, development builds):** an own-engine tab now opens websites, over `https` and without scripts and cookies, in locked-down processes. Many pages look different or stay empty; **Open in system engine** shows the same page in the usual engine. The switch in Settings > System stays off by default, and public releases do not have it. `SECURITY.md` says how websites are shut out again if a serious flaw is found.
- **No needless work for pictures below the screen (development builds):** the own engine no longer looks again after every drawing at pictures past the edge of the screen for which there is nothing left to do. The nightly fuzzing found it.
- **Live sites compared with the saved pages (development):** one command, run by a person about once a month, opens each page of the own engine's reading list on its site in WebView2 with scripts off, once and as slowly as the site asks, and says whether it is the same, has new contents only, a changed layout, or is gone. New stories do not count as a change. It never asks Project Gutenberg or lite.cnn.com for anything, but lists their pages for a person to open. It refuses to run in CI and changes no saved page.
- **Old pages and system colours in the own engine (development builds):** pages without a doctype, or with an old one, are laid out more as in Edge: percentage heights look past boxes without a height, the page fills the window, and lines are only as tall as what is on them. The colour names of the system, such as `Canvas` and `ButtonText`, work, with the same values on every computer. The own engine now passes 7,067 of the 7,695 public layout tests of its second milestone (91.8%, the target was 80%), and `docs/engine-milestones.md` says what still fails and why.
- **The own engine is faster and takes less memory (development builds):** all 24 saved pages now stay within their memory budget at 100% and 150% zoom, and all of them meet every speed goal, 18 before. A long Wikipedia page shows after 43 ms instead of 250. The illustrated Pride and Prejudice shows after 36 ms and is complete after about 127, instead of 575 for both, and takes 101 MiB instead of 167. Resizing and zooming take about half the time. For long text and a large first picture the page process now uses a second processor core. Long pages show their start before the rest is laid out, and a damaged picture further down may be replaced only after the page is complete.
- **Very large pages are cut short instead of ended (development builds):** style rules, attributes and lines of text now have limits too, so a page made to have far too much of any of them shows its beginning with the usual notice, where its page process was ended for taking 1 GiB before.
- **Pages that forward by themselves in the own engine (Windows, development builds):** a page never moves the person on without asking. One with `<meta http-equiv="refresh">` or a `Refresh` header stays, a notice says where it wants to go, and **Go to** opens that by the same rules as a link. A page that only loads itself again gives no notice and is not reloaded. An address that the own engine cannot open, such as `mailto:`, has a notice without a button.
- **Speed on the saved pages (development):** one command times each of the 24 saved pages in a real page process on Windows: first show, complete page, scroll, resize and zoom steps, and the longest wait for the wheel while the page loads. It compares each with its goal, a fixed time or what WebView2 took on that page if that is longer. Pull requests show the times before and after the change, and never fail for them.
- **The reading tasks are replayed on the saved pages (development):** every change of the own engine now also uses the 24 saved pages as a person would, on Windows and Linux: it follows their links and links to a part of the page, comes back, finds words, copies paragraphs and the whole page, and zooms to 150% and back. Links, places, copied text and the number of matches have to be the same as in the system engine. 146 of 149 tasks go well and have to go on doing so; the other three wait for drawings (SVG) inside a page to take their room.
- **Copying in the own engine is closer to Edge (Windows, development builds):** a paragraph copied from a table cell ends without an empty line, buttons no longer add one, picture buttons give their words, and spaces and line breaks around tables, `<br>` and `<pre>` are as in Edge. Links to a part of the page now leave the room above it that the page asks for with `scroll-margin`, and an empty anchor before a box that stands apart (`position: absolute` or `fixed`) leads to the text after it.
- **Back after two quick jumps in the own engine (Windows, development builds):** Back returns to where a part of the page was left also when the next jump came before the page process had answered the one before. Until now a jump to a part that is not there was then forgotten, and Back changed only the address.
- **Columns in the own engine (Windows, development builds):** text, lists and boxes are divided between columns where a page asks for it with `columns`, `column-count` or `column-width`, as low as they can be or filled one after the other, with the lines between them (`column-rule`) and `break-inside: avoid` and its like. Clicking, marking, copying, finding and links to a part of the page work in every column. The rules were measured in Edge. All 24 saved pages of the reading list now look as they do in the system engine, 20 before. Tables, floats, flex containers and grids stay whole in one column, and `column-span` is ignored. There is a new Columns test page.
- **Links to a part of the page in the own engine (Windows, development builds):** contents lists and footnotes work. A link to an `id` or an old `<a name>` goes there without loading the page again, found by the same rules as in Edge, names with other letters and percent codes included; `#` and `#top` lead to the top, and a part that is not there leaves the page where it is. Each is a step in the tab's Back list, and Back returns to where the page was left. While a page still loads it goes there once the part arrives, unless the person scrolls first. The address field takes such addresses too, and the new Sections test page has a contents list and footnotes to try.
- **Dependency (Linux):** `field-offset` 0.3.8 replaces 0.3.6, which its publisher withdrew. GTK's Rust bindings use it; nothing changes in the browser.
- **Own engine pages that kept one processor core busy for minutes (development builds):** two kinds of small page took four times as long when they were twice as large: thousands of `<html>` or `<body>` tags with attributes, and thousands of elements side by side under a rule with `~`. Their time now grows with the page. Measured in the engine alone: 40,000 `<html>` tags in 39 ms instead of 1.5 s, and 40,000 elements under a rule of 60 parts in 0.3 s instead of 6.8 s.
- **More saved pages look right in the own engine (development builds):** 20 of the 24 saved pages of the reading list now look as they do in the system engine, 12 before, and every one that passes has to go on passing. The other four wait for CSS columns (issue #330). For that the own engine learned `white-space: break-spaces`, `<picture>` with `media` and `type`, `transform` where it only moves a box, `-webkit-line-clamp` in a `-webkit-box` (without the ellipsis), and a box of the right size for `<video>`, which holds what the page has for browsers that cannot play it. The comparison has two more accepted exceptions, each counted in a column of its own: words cut off only by a box that can be scrolled to them, and pictures of kinds the own engine does not have for which the page gives no size.
- **Find in page in the own engine (Windows, development builds):** Ctrl+F in an own-engine tab opens the browser's own find bar, also from the Menu and the menu of a right-click on the page. Matches are the same as in Edge: capitals and accents do not count, and a match can go on in the next line but not in the next paragraph. All are yellow, the current one orange, and the bar counts them ("3 of 12"), up to 1,000. Enter and F3 go to the next match, with Shift to the one before. The bar stays open while the page is scrolled, clicked or still loading and comes back with its tab; Escape closes it before it stops a page from loading, and the current match is then marked. The words go only to the locked-down process of the page being searched, only while the bar is open, and are never saved.
- **Boxes that scroll on their own in the own engine (Windows, development builds):** boxes with `overflow: auto` or `scroll` have scrollbars of their own, down and sideways, each direction by itself, with the page's plain look. The bars take their room from the contents, and `auto` shows them only when something reaches out, as in Edge. The wheel scrolls the innermost box under the pointer that can still go that way, then the box around it, then the page. Links, right-clicks and marked text follow what a box has scrolled to, text marked past a box's edge scrolls it, and a page opened at a `#section` scrolls the boxes around it. A box keeps its place when the window is resized, the page zoomed or a style sheet arrives late. The keys scroll only the page. The new Scrolling boxes test page, linked from Start, has the same sizes and places as in Edge. 13 more public layout tests pass (7,028 of 7,695, 91.3%).
- **Memory budgets for the own engine (development):** each of the 24 saved pages is now opened in a real page process on Windows and scrolled from start to end, and the most memory that takes, with the browser's copy of its picture, may be no more than what a first tab with the page adds in WebView2 with scripts off. Pull requests check this at 100% zoom, the nightly run and releases at 150% too. 23 pages are within their budget at both zooms, most with less than half of it, and may not go over it any more. The illustrated Pride and Prejudice takes about 170 MiB of the 114 it may and is only reported until it meets that.
- **Saved pages are compared with the system engine (development):** every change of the own engine now opens the 24 saved pages of the reading list in it, on Windows and Linux, and compares every word and picture with what WebView2 showed: text out of place, hard to see, missing, cut off, overlapping or in another order, and pictures missing or misplaced. 12 pages pass from the start and have to go on passing; what the others lack is in `engine/tests/saved-pages/first-results.md`. The accepted exceptions are listed, and the public logs have page names and numbers only, never anything from a page.
- **Copying text in the own engine (Windows, development builds):** Ctrl+C, Ctrl+Insert and Copy in the menu of a right-click on marked text copy it as plain text, with the line breaks, tabs between table cells and spaces in `pre` that Edge copies, but without soft hyphens and with ordinary spaces for non-breaking ones. The menu of a page has Select all. A page cannot put anything on the clipboard by itself: the browser takes one answer to the person's own request, from the tab being looked at, within 2 seconds and up to 8 MB, and removes control characters. Otherwise the clipboard keeps what it had, and a notice says so when the page did not answer or the text was too long.
- **Own engine pictures take less memory (development builds):** the own engine keeps only the pictures near the screen decoded, close to the size they are shown at, instead of all of a page's at their full size. Pictures further down are ready before the page scrolls to them, and a hidden tab gives up all of them until it is shown again. At most 256 MiB of decoded pictures are held at once, scaled copies included, so a large picture far down a page no longer leaves others without room. A page of our own with 164 pictures, as many and as large as in the illustrated Pride and Prejudice, holds at most 15 MiB of them while it is read to its end, where all of them take 439 MiB. Pictures shown at half their size or smaller can differ slightly from before; all others look the same.
- **Scrollbars and sideways scrolling in the own engine (Windows, development builds):** an own-engine page that is higher or wider than its area has a scrollbar at the right or bottom. Drag the thumb, also with the pointer outside the page, or press beside it and hold to go on a screen at a time; neither marks text nor follows a link. The bars take their room from the page and disappear when nothing scrolls, as in Edge, are as wide as Edge's at every display scale and zoom, and look the same on every page. Wide pages also scroll with Shift and the wheel, a wheel that turns sideways and the Left and Right keys, marking text past a side scrolls there, and Back returns to the position sideways too. `overflow`, `overflow-x` and `overflow-y` on the root element or the body decide what the page area does, with every value; boxes inside a page that scroll by themselves are not supported yet.
- **Saved pages of real sites (development):** a program for developers saves the pages of the own engine's reading list into a private repository, slowly and as each site's `robots.txt` asks, and records beside each what WebView2 shows for it with scripts off: where every word and picture is, what can be seen, and the memory and time it takes. This repository has only the addresses, days and checksums. The pages of Project Gutenberg and lite.cnn.com, which do not want programs, are opened by a person. The own engine will be compared with these records; nothing in the browser changes.
- **Ways into the own engine and back out (Windows, development builds):** with the own engine turned on, right-clicking a website offers Open link in own engine or Open page in own engine, and the menu of its tab Open in own engine. The way back, Open in system engine, stands in the site panel, the tab menu, the "This page isn't responding" prompt and beside the new notice that Ctrl+P gives, which says that the own engine cannot print yet. Each opens a new tab in front and leaves the old one as it is; no tab ever changes its engine. An own-engine tab says "Own engine" beside the connection lock, and its site panel now has the usual connection words and says that scripts are off and no cookies are kept. Test pages open in no other engine, a page with a bad certificate offers no way around it, and private windows have none of this.
- **Own engine round corners, long words and logical properties (development builds):** the own engine draws `border-radius`: round and elliptical corners of backgrounds, background pictures and borders in every style, and of what `overflow: hidden` cuts, clicks included. `overflow-wrap` and `word-break` break long words and addresses where Edge does and count when a box is as wide as its contents. Margins, padding, borders, sizes and positions also work by their logical names (such as `margin-inline`, `inline-size` and `inset`), for text from left to right, and `position: sticky` boxes stay in their place without sticking, while what they contain is placed and layered as in Edge. The Boxes and Article test pages show them. Up to 16 round boxes in each other cut what is in them; further out they cut it to a rectangle. 63 more public layout tests pass (7,015 of milestone 2's 7,695, 91.2%), and 215 of the 578 size and position checks.
- **Links in new tabs and right-click menus in the own engine (Windows, development builds):** Ctrl and a click, or a middle-click, opens a link of an own-engine page in a new own-engine tab behind it, which is loaded but not drawn until it is shown. A link that asks for a new window opens one in front, and closing that tab returns to the page. Right-clicking a link offers Open link in new tab, Open link in system engine and Copy link address (without a username or password); right-clicking the page, Shift+F10 or the Menu key offers Back, Forward, Reload and Open page in system engine. Test pages have no system engine items. The browser draws the menus itself, and a page process only says which link is under the pointer.
- **Marking text in the own engine (Windows, development builds):** text on an own-engine page can be marked with the mouse and with Ctrl+A, and a click marks what it marks in Edge: a double-click the word with the space after it, a triple-click the paragraph, Shift and a click up to there, and a drag after a double-click whole words. A selection follows the order of the page's HTML, leaves out `user-select: none`, text made by style sheets, list markers and what form fields hold, and stays on its text when the page is scrolled, resized, zoomed or still loading. A drag past the upper or lower edge scrolls, faster the further away it is, and a drag that starts on a link marks its text and does not follow it. The colour behind it is light blue, or grey while the page does not have the keyboard, darker on a dark page; pages cannot choose it. On the Long test page a step of marking takes at most 3.2 ms in 95 of 100 cases, scrolling included. Copying is not there yet.
- **Own engine pages that fit the window (development builds):** the own engine follows `@media` rules by width, height, orientation, shape and resolution, in the old and the range form, and lengths in parts of the window (`vw`, `vh`, `vmin`, `vmax` and the small, large and dynamic ones), and styles a page again when the window is resized or the page is zoomed. A page keeps its old styles until the new ones are ready if that takes longer than 0.1 seconds, and then loads the pictures that only the new size needs. `prefers-color-scheme` is light. `@supports` answers what the engine really supports, `selector()` included. `:hover`, `:focus`, `:active`, `:visited` and `:target` no longer make the engine drop a rule that lists them, `:checked` and `:disabled` follow the HTML, and 164 more public layout tests pass (6,952 of 7,695).
- **Own engine variables and `calc()` (development builds):** the own engine understands CSS variables (`--name` and `var()`), with fallbacks and in shorthands, and `calc()`, `min()`, `max()` and `clamp()` wherever a supported property takes a length, a percentage or a number, units mixed. Variables that refer to themselves in a circle are missing, as the standard says. A page cannot use them to take up memory or time: one value becomes at most 64 KiB long and all of a page's 32 MiB, and values that double at each step stop there. Other functions, such as `sin()`, are ignored and named among what a page had ignored. The Broken test page shows a sine and an `oklch()` colour as examples of what is not supported, in place of `calc()` and variables. 168 more public layout tests pass (6,788 of milestone 2's 7,695, 88.2%), and 204 of the 578 size and position checks.
- **Own engine says what is missing from a page (Windows, development builds):** when part of a page is missing, one notice says so, with a button for what can help right beside it. A page that is too large, has more files than the own engine loads, or whose site refused the request (such as 403) offers **Open in system engine**; a connection that broke off and style sheets that could not be loaded offer **Try again**. A page that broke off before anything readable had arrived shows a refusal page. Missing pictures give no notice, and neither does pressing Stop.
- **The page before stays until the new one shows (Windows, development builds):** opening a page in an own-engine tab no longer leaves an empty area. The page before stays in view until the new one has something to show, also when that is on another site and has a page process of its own; the old process ends with the new page's first picture. Once the site has answered, the address field shows the new address and the page before takes no more input; until then, after a link or Reload, it can still be scrolled and its links clicked. Stop shows what has arrived, or returns to the page before if no text has. Waiting for a slow server never counts as a page that does not respond. A very large page before is given up early to make room, so Stop then shows the new page even without text.
- **A typed login is never searched:** text without spaces that looks like `name:password@host`, typed without `https://`, could be sent to the search engine, for example when the username has a `_` or starts with a digit. It is refused now, with the message that addresses with usernames or passwords always had, and the list under the address field no longer offers to search for it. An own-engine tab shows its refusal page for addresses with a login, or that message where it is unclear where the password ends. Text that is also an ordinary address, such as `localhost:8080/@page`, still opens.
- **Own engine grid (development builds):** the own engine lays out `display: grid` and `inline-grid`: fixed, `fr`, `auto`, `min-content`, `max-content`, `minmax()`, `fit-content()` and `repeat()` tracks with `auto-fill` and `auto-fit`, named lines and areas, automatic placement, spans, alignment and `gap`. `justify-self` and `justify-items` also move ordinary blocks, as in Edge. A grid has at most 10,000 rows and as many columns, an almost empty huge one costs little, and grids and flex containers in each other stay fast at the depth limit. `subgrid` and masonry are not supported and named among what a page had ignored. The new Grid test page, linked from Start, looks the same as in Edge apart from the smoothing of letters. A page with hundreds of thousands of different styles, or of very long lists of tracks, now shows its beginning with the usual notice instead of ending at the memory limit. 294 more public layout tests pass (6,620 of milestone 2's 7,695, 86.0%), and 201 of the 578 size and position checks.
- **Own engine pages show while they load (development builds):** a page in the own engine now shows once some text and the style sheets named at its top are there, at most 3 seconds after the site's answer, and can be scrolled and its links clicked while the rest loads. Late style sheets and pictures are added as they come, about 4 times a second at most. Pictures with a stated size keep their space from the start, and a missing picture's description shows only once it failed. The text at the top of the window stays where it is; Back and Reload return to the old place once the page is long enough, and a page opened at a `#section` goes there when it arrives, both only until you scroll. The tab shows that it is loading, and Stop works, until everything has arrived or failed; a slow file no longer makes the page count as not responding. A page has at most 2,304 pictures (2,816 before).
- **Own engine attacked before it opens websites (Windows, development, most of it not reachable yet):** agents that had not written the own engine attacked its lockdown, messages, address rules and readers. What they tried, what held and what did not is in `docs/research/engine-attack-review.md`; it is not an independent review by a person. Fixed: a page process that reads nothing can no longer make the browser hold more than about 96 MiB for it; nothing in the computer's own network is contacted, also where IPv6 gives every device a public address; after a click on a link the tab keeps the address of the page it shows until the other site answers; what a site's certificate names leaves no mark by which other sites could recognise the person; the job, its limits, the missing privileges and LPAC are confirmed too before a process runs; a click is good for a link for 5 seconds and only while its tab is shown. In every tab, characters that turn the direction of text are removed from page titles. Issues #296 to #302 have the rest.
- **Own engine and old HTML attributes (development builds):** the own engine follows the attributes that pages used before style sheets: sizes, colours, alignment, borders and spacing of tables and their cells, `<font>`, `<center>`, `<nobr>`, `<hr>`, the colours and margins of `<body>`, pictures at a side with room around them, and line breaks that go on below them. Their values are read by the HTML standard's rules, and style sheets win over them. A discussion in nested tables, built like Hacker News, shows each reply indented by its level: that is the new Discussion test page, linked from Start. 83 more public layout tests pass (6,326 of 7,695, 82.2%), and 126 of the 578 size and position checks.
- **Own engine addresses are remembered (Windows, development builds):** own-engine tabs on a website are saved with the session and come back in the own engine while the switch is on, each checked again as if it had just been typed; an earlier version opens a new-tab page in their place. Duplicate tab, Reopen closed tab and Reopen closed window keep the engine and the address. Websites that were shown in the own engine are in the browser history with their title; refusal pages and a site's error pages are not. Nothing else of them is kept on disk, and Clear browsing data covers both. If the own engine cannot start, new-tab pages stand for its tabs until the next start and a notice says why, instead of the browser not starting.
- **Own engine JPEG, GIF and `data:` pictures (development builds):** the own engine shows JPEG pictures, baseline and progressive, grey, colour and CMYK, and the first frame of GIF files, transparent and interlaced ones too, beside PNG. JPEG and PNG pictures are turned as the camera noted in them. Pictures written into a page or style sheet as `data:` addresses show; `data:` links and style sheets do nothing. 56 small files show the same pixels as in Edge, except for 6 that are cut off or lack something. A picture over 16,384 pixels a side or 64 megapixels, or of a kind that is not supported, such as SVG and WebP (known by how its address ends), keeps its space without a broken-picture frame and shows only its description. Pictures are decoded one at a time and only into memory that the page's text leaves, so a picture never cuts the text or ends the page: a progressive JPEG of 64 megapixels takes 640 MiB while it is decoded and 256 MiB afterwards. The JPEG library, `zune-jpeg`, is used without its `unsafe` code. New examples on the Pictures test page. 6,243 of milestone 2's 7,695 public picture tests now pass (81.1%). JPEG, GIF and `data:` readers are fuzzed every night.
- **Library reviews, threat list and a daily check of the published version (development):** CI checks with `cargo vet` that every library in the own engine's programs, in exactly the version used, has a review published by somebody else or a written record of ours in `docs/library-records.md`; records for the libraries that had none are written. Any other library fails the check in a new version until somebody lists it. `SECURITY.md` begins with the own engine's threat list, the risks we accept and how soon we aim to fix a serious flaw: 7 days after a fix exists, or after 30 days without one a version without the own engine's switch. The daily vulnerability check also examines the newest published version; the three `serde_json` advisories do not affect 0.23.0, for the reasons in `.github/published-advisories.toml`.
- **Own engine refusal pages (Windows, development builds):** every website address an own-engine tab does not open now gets a page that says what happened, why, for which address and what can be done: no secure connection, a certificate that is expired, withdrawn or not the site's, a site that is not found, not reached or not answering (with a word about VPNs), too many redirects, files, plain text and other kinds, local addresses, other ports, and a network process that stopped or could not be locked down. Only a bad certificate offers nothing but **Try again**. Where a site forwarded to a refused address, the page names it. With a proxy or proxy script set in Windows no website will open in the own engine; settings that are only detected automatically do not count. The stopped page of a website also offers **Open in system engine**. The local diagnostics count each refusal by a code, without the address. In every build an address with a username or password typed into an own-engine tab now gets such a page, and so does one that is too long, in place of an error; the address is shown and opened without the sign-in details.
- **Own engine links between websites (Windows, development builds):** in an own-engine tab links lead to other pages of a site and to other sites, and Back, Forward and Reload work there, each page again where it was scrolled to. Where a page ends up after all redirects decides whether it keeps the page process or gets a new one. A website cannot open the browser's own pages, test pages included, and a notice says when a link is not followed: to another part of the same page, to a mail address and the like. Style sheets and pictures are used again from memory, at most 8 MiB for a tab, as long as the tab stays on the site and the server allows it; Reload asks for everything again.
- **Own engine zoom (Windows, development builds):** own-engine tabs zoom like website tabs, in the same 17 steps from 25% to 500%, with the keys, Ctrl with the wheel and the Menu row. Text wraps to the window again, and the text at the top of the window stays in place; zoomed in and back out without scrolling, the page is exactly where it was. The zoom belongs to the tab and stays through links, Back, Reload and a new page process; after a restart it is 100%. Find and print there now say that the own engine cannot do them yet.
- **Own engine expiry and Windows rule (Windows):** a public build whose own engine opens websites does so only for 60 days after it was built, because nothing updates Rust Browser by itself. During the last 14 days a notice says how many days are left, until it is put away for that run of the browser; after them a refusal page says that a newer version is needed and offers Open in system engine. A clock set to before the build is refused too. Websites need Windows 11 or later in every build. Test pages, the rest of the browser and builds from source do not expire. The release workflow gives the public Windows build its time, and a build marked as public without a valid time fails. Public releases still have no switch for the own engine.
- **Own engine tables (development builds):** the own engine lays out tables, from HTML or made by `display` alone: automatic and fixed column widths, cells over several rows and columns, captions, header and footer groups, column elements, vertical alignment, separate and shared borders and empty cells. A cell spans at most 1,000 columns and 65,534 rows, and tables in each other stay fast at the depth limit. The new Tables test page, linked from Start, looks the same as in Edge apart from the smoothing of letters and of dashed lines. Pages in quirks mode get the cell heights and margins that Edge gives them. The old attributes for tables, such as `width` and `border`, came later (above). 669 more public layout tests pass (6,235 of 7,695, 81.0%), and 119 of the 578 size and position checks.
- **Own engine opens a page from a server (Windows, development builds):** an address typed into an own-engine tab now goes all the way: through the browser's rules, the locked-down network process and a page process of its own, into the window with its style sheets, pictures and title. The tab shows that it is loading until every file has arrived or failed. Until the site answers the page before stays, and Stop returns to it; after that Stop keeps what has arrived. Each site has a page process of its own, Reload always starts a new one, and the network process runs only while a tab shows or asks for a real site. If it ends, loaded pages stay and what was loading fails. An address that gives no page shows a page of the browser's own with a Try again button. Nothing of a page is kept on disk. Closing an own-engine tab now ends its page process at once instead of a second later.
- **Own engine text encodings and gzip (development builds):** the own engine reads pages and style sheets in every standard text encoding, no longer only UTF-8, and unpacks gzip as they arrive. The encoding is the one that a byte order mark, the server or the page declares; without one it is UTF-8 if the text can be that, and else windows-1252. A page over 16 MiB shows its beginning with the usual notice, and so does a damaged or cut one, without the notice, as far as it was readable. A style sheet that is damaged, cut or over 4 MiB is missing, like those that take a page and its style sheets over 32 MiB. 37 more public layout tests pass (5,566 of 7,695, 72.3%, together with flexbox). Test pages look as before.
- **Own engine flexbox (development builds):** the own engine lays out `display: flex` and `inline-flex`: direction, wrapping, growing, shrinking, `order`, alignment on both axes, `auto` margins, smallest sizes and `gap`. Pictures keep their shape, and flex containers in each other stay fast at the depth limit. The new Flexbox test page, linked from Start, looks the same as in Edge apart from the smoothing of letters. 5,529 of milestone 2's 7,695 public picture tests now pass (71.9%), and 98 of the 578 size and position checks.
- **New own engine tab (Windows, development builds):** the Menu item New own engine tab replaces Own engine test pages and opens the Start test page with an empty address field ready for typing. A typed address, or one chosen from the suggestions, opens there (above). Typed words offer a search in the system engine, which opens in a new tab, and Back returns to the page before. Bookmarks and history entries chosen in an own-engine tab open a new system-engine tab. Duplicate keeps such a tab in the own engine.
- **Own engine message limit (Windows, development builds):** what a page process sends can no longer fill the browser's memory or keep it from doing anything else. At most 256 messages wait in the browser, about 2 MiB; a page process that sends more has to wait. The browser handles a part of them at a time and does everything else that waits in between, so the mouse, the keyboard, other tabs and closing the tab work while a page floods it. Before, one second of titles took over 100 MiB, and a flood of 15 seconds held back timers, which Windows treats like the mouse and keyboard, for all of it. A page is no longer taken for one that hangs because the browser itself was busy.
- **Own engine pages arrive in pieces (development builds):** the own engine no longer gets a page whole. It reads the contents as they come, asks for each style sheet and picture when it finds that it needs it, and says when the page can be shown and when it is complete; however a page arrives, it ends the same. Loading is cut into short pieces of work, so a page process still answers and takes input while a large page loads, and a page that waits for a file is not taken for one that hangs. Test pages open this way and look as before. A page process that asks for a file no page may have, such as one on the computer, is ended, and what page processes say to the browser is fuzzed every night.
- **Own engine network process (Windows, development builds):** what fetches real sites for the own engine now runs in a small program of its own, `rust-browser-network.exe`, locked down like a page process and in a new Windows container at every start. It can reach the internet, but it cannot make windows, start programs or open your files. It is ended when it uses over 256 MiB, does not respond for 5 seconds or sends something it never should; requests under way then fail, and the next one starts a new process. Withdrawn certificates are refused, which is checked with real ones every night. What a certificate names is asked only at public addresses, so a website can no longer make Windows contact devices on the local network. The Windows packages contain the program, with its cryptography built from source.
- **Own engine pages without scripts (development builds):** the own engine shows what pages hold for browsers without scripts. Text fields, buttons, checkboxes, radio buttons, lists, text areas and file fields are plain boxes at about Edge's size with their labels, values or placeholders, and do nothing; a password shows as dots and hidden fields not at all. `<details>` is always open. A page in an `<iframe>`, `<object>` or `<embed>` is not loaded: a link to it stands in its place. An `<object>` that is not a page, `<video>` and `<audio>` show what stands in for them. New Forms test page.
- **Fix (Windows):** the library column keeps the keyboard when it opens. The first time it opened in a window, it lost the keyboard to the page beside it a moment later. It could also, rarely, stay empty until something changed.
- **Own engine memory limit (Windows, development builds):** the browser now checks the memory of every page process every 10 ms on a thread of its own and ends one over 1 GiB even while the browser is busy. When Windows runs low on memory, it ends the own-engine page that uses the most, hidden ones first, and the stopped page says why.
- **Own engine style sheets and pictures (development builds):** the rules and the library that fetches now also load a page's style sheets and pictures from the test server. A style sheet has to be `text/css`, a picture has to start like a PNG, JPEG or GIF file, and a file that its site keeps to itself is missing. Style sheets go before waiting pictures, with at most 2 requests at once for a server and 8 for a tab. A page loads at most 64 MiB, 56 MiB of them pictures, with at most 1,000 requests and 256 style sheets. Icons, preloads, pings and the like cause no request. Connections and what TLS remembers are used only within one tab and site and dropped after 15 seconds unused, and leaving a page ends its requests. How a picture is known is fuzzed every night.
- **Own engine requests (development builds):** the rules for contacting real websites and the library that fetches now load a page over HTTPS from a test server on the same computer. Up to 20 redirects are followed, each new address judged like a typed one. A server has 30 seconds to start its answer and may not fall silent for 30 seconds after that, a page that breaks off or is over 16 MiB is handed on as far as it came, and each way to fail has a reason of its own. A busy server that names a wait of up to 10 seconds is asked once more. Pages are asked for only at public internet addresses on port 443, checked on the address really connected to. A request says only what the browser's rules write, without cookies or a referrer. This computer's own check decides on certificates, and only HTML is accepted as a page. The way to the test server is compiled into test builds only, and how servers' answers are read is fuzzed every night.
- **Own engine stopped page with a button (Windows, development builds):** the stopped page of an own-engine tab is now a page of the browser's own toolbar page, like the new-tab page, instead of text painted in the page area. It keeps its one sentence for each cause, shows the address, and has a Try again button, which does what Reload does in a new page process. It works with the keyboard, tells screen readers its heading, cause and button, and fits narrow windows, vertical tabs and every theme. Find and zoom on it say that they need a website page.
- **Own engine page containers (Windows, development builds):** every page process now runs in a Windows container of its own, with a random name that is never used again. Its folder and registry entries are deleted before the page process runs, and a page whose container cannot be made, confirmed or deleted does not open. Tests show that one page process cannot open another, find its named memory, or write files or registry keys. Containers left by a crashed browser are cleared the next time an own-engine tab opens, and the page program's folder left by one can no longer keep pages from opening. Opening a test page takes about 11 ms longer. Packaging refuses a page program built for tests.
- **Own engine web addresses (development builds):** links, style sheets, `@import` and pictures on the own engine's pages resolve their addresses by the URL standard, `<base>` included, and addresses over 8,192 bytes are refused.
- **Own engine layout tests (development):** the public layout tests now count the 7,695 picture tests that need only milestone 2's features, with milestone 1's share still reported, and check the sizes and positions stated by 578 more public pages without running their scripts.

## 0.24.0 (release candidate, not published)

- **Release:** Rust Browser's own password store on Windows, password import, the Passwords list, the Black theme and the flicker fixes. The own engine is still in development: its switch and test pages are left out of public releases, although its page program (`rust-browser-page.exe`) and font licence are in the Windows packages. The installer's upgrade check now starts from the published v0.23.0 (`aaa7786`) instead of v0.22.2. Release notes: `release-notes/v0.24.0.md`.
- **See, search and delete saved passwords:** Settings has a new section, Passwords, that lists the site and username of every login saved in the profile, with search by site or username and a link to Import from another browser. Show fetches and shows one password until it is hidden, the list changes or Settings closes; Delete asks first and removes that one login. The list never holds a password. On Linux opening Settings never asks for the keyring: a locked or missing one is reported, with a Try again button that asks to unlock it. Private windows show no passwords.
- **Import passwords from another browser:** Settings has a new section, Import from another browser, with export steps for Chrome, Edge, Brave and Firefox. Import passwords takes the CSV file one of them exports, keeps every login you already have, and reports how many were added and how many rows were skipped and why; it turns "Save and fill passwords" on, with a button to turn it off again, and reminds you to delete the file. Windows adds the logins to Rust Browser's own store in one write, Linux to the desktop keyring (a locked or missing keyring is reported). No site, username or password from the file appears in a report, notice or log, and private windows cannot import. Import bookmarks moved here from the Bookmarks page, and "Offer to save passwords" is now called "Save and fill passwords".
- **Rust Browser keeps its own passwords on Windows:** "Offer to save passwords" now works on Windows as on Linux. After you sign in, the key button in the address field offers Save, Never for this site and Not now; a saved login is listed there on its sign-in page and filled only when you choose it. Logins are kept in `logins.json` in the profile's folder, each password encrypted by Windows for your account, at most 20 for one site; a file that cannot be read is left as it is. WebView2's own password saving is turned off; passwords it saved before cannot be moved, and a profile that had the switch on is told so once. Contact-detail autofill stays with WebView2. The form helper runs in a script world of its own that page scripts cannot see or call, only in the top document, and a new tab's first page waits up to 2 seconds for it. Private windows never save or fill. Clear browsing data with Saved passwords removes both Rust Browser's logins and WebView2's old ones. The form helper's script and message checks are now shared by both platforms (`src/forms.js`, `src/forms.rs`).
- **Password import, reading the CSV:** `src/password_import.rs` reads a passwords CSV exported by Chrome, Edge, Brave or Firefox and works out which logins an import would add, with a report that counts every row once: added, already saved (the saved login is kept), repeated in the file, not an HTTPS site (or HTTP on this computer), an HTTP authentication login, a site set to never save, past the limit of 20 logins for one site, or empty or not valid (named by row number). Columns are found by their names (Chromium's aliases included) in any order, with quoted fields, a byte order mark and either line end. A file over 10 MiB, a folder or a file without url and password columns is refused before anything is imported. No field of the file appears in a message. The rules for which sites and logins are kept moved from the Linux form helper to the shared `src/logins.rs`.
- **Own engine milestone 1 result (development):** the share of the public layout tests the own engine passes, beside Edge's result, the time and memory each test page needs on Windows and Linux, and what still fails by cause are recorded in `docs/engine-milestones.md`, the record each engine milestone adds to. Fixed on the way: a new formatting context that cannot go beside floats waiting for its margin leaves the floats where the margins before it take them; a border width inherits even where the border has no style; a border or background colour of `currentcolor` inherits as itself, so it is the child's own colour; spaces kept by `pre-wrap` at the end of the last line, or before a forced break, count for alignment as far as they fit.
- **Own engine speed (development builds):** scrolling and resizing the own engine's test pages are four to eight times faster. On the largest page, Long, at 1920x1080 95 of 100 scroll steps take under about 2.5 ms (the goal is 7 ms, 16.7 ms at 4K) and 95 of 100 resize steps under about 9 ms (the goal is 16.7 ms), and Long's first picture comes about twice as fast. A resize reuses a paragraph's lines when nothing they are made from has changed, dashed and dotted borders are drawn only where they show, and fills, letters and colours are drawn without making new memory for each. Pages look exactly as before, and Long takes about 10 MiB less memory.
- **Own engine nightly checks and fuzzing (development):** every night a workflow draws all 22,578 public pages that run no script, to find crashes and hangs, reports how many of the layout tests pass, and fuzzes the HTML, CSS and PNG readers for 5 minutes each. It can be started by hand for a pull request, and a failure blocks nothing. A release now waits for the same full run on Windows and Linux. An input that crashes a reader becomes a crash test, which every pull request for the engine runs. The first ones found are fixed: a `<selectedcontent>` inside an `<option>` was copied into itself, so a page of 80 characters grew to 2 million nodes and the page process hung, and the arithmetic on a PNG file's size overflowed before the size was checked (the picture was refused either way). See `engine/fuzz/README.md`.
- **Own engine Broken and Long test pages, partial results (development builds):** two more test pages, linked from Start. Broken has damaged HTML and style sheets, features the engine does not have, characters its fonts do not have and right-to-left text; Long is the log of a made-up weather station with about 10,000 elements, 15,000 words, 50 pictures and one screen full of small text. A picture stops at 1 million drawing steps, and a page stops at 2 million nodes or when its boxes and text would take more than about 850 MiB, so that it is not ended for using more than 1 GiB; the page shows what it has, and the notice bar says so until the tab moves to another page or the notice is dismissed. A picture that takes longer than 5 seconds counts as a hang even if the page process still answers. The list of what a page had ignored now names elements that are not drawn as they should be (tables, forms, video, SVG and others). Fixed: the empty boxes of a missing letter made of several characters (as in Hindi) lay over each other. CI reports each test page's drawing times and peak memory in the job summary and enforces a memory limit for each page.
- **Own engine layout tests (development):** engine pull requests now run 4,526 picture tests and 654 crash tests of web-platform-tests on Windows and Linux. They are fetched at a pinned commit, and the engine draws each test and its reference page, which must look the same. At the first run 4,082 of them pass (90.2%) and no page crashes or hangs the engine. Tests on the must-pass list can no longer break unnoticed. A full run also draws the other 18,052 public pages that run no script. How to use it: `engine/tests/wpt-layout/README.md`.
- **Own engine pictures (development builds):** the own engine shows PNG pictures, as `<img>` and as backgrounds with `background-repeat`, `background-position` and `background-attachment: fixed`. A picture gets its size from the style sheet, the `width` and `height` attributes or its own file, and keeps its shape. The browser hands a picture's bytes to the page process, which checks its size before it decodes it; a file that is missing, damaged, too large or breaks the decoder shows as missing (an icon with the `alt` text, or a frame of its size) and the rest of the page goes on. Not supported yet: other formats, `background-size`, gradients, pictures as bullets or in `content`, and colour profiles. New Pictures test page, linked from Start. Also fixed: an inline element that a block splits no longer has its left margin, border and padding a second time after the block.
- **Own engine lists and generated content (development builds):** the own engine draws list items with their bullets and numbers (all `list-style` types of CSS 2, beside the item or inside it, with HTML's `start`, `reversed`, `value` and `type`), and the text a style sheet makes with `content` on `::before` and `::after`: strings, counters, attributes and quote marks, with `counter-reset`, `counter-increment` and `quotes`. `<q>` has its quote marks. Bullets have Edge's sizes and places. Pictures as bullets are ignored, and Armenian and Georgian numbers show as empty boxes because the shipped fonts do not have those letters. An empty line between floats now goes where Edge puts it. New Lists test page, linked from Start.
- **Own engine positioning and floats (development builds):** the own engine lays out `float`, `clear` and `position` (all but `sticky`), and paints in CSS 2's order with `z-index`, `opacity`, `visibility` and `overflow: hidden`. A click finds what shows on top, and a fixed box stays in place while the page scrolls. Shapes are cut to what shows before they are filled, so huge boxes cost no more than the page area. The new Magazine test page shows all of it.
- **Own engine text (development builds):** the own engine shapes text with `harfrust` (kerning and ligatures) and breaks it into lines where the Unicode rules allow, with bold and italic Liberation fonts beside the regular ones (about 3 MB more in the browser). It supports `font` and its parts, line height, alignment with justify, indent, letter and word spacing, case, underlines and the other text lines, `white-space` with tabs, `vertical-align` and `inline-block`. A character the fonts do not have shows as an empty box; right-to-left text is drawn from left to right. A page's text is shaped once and reused on every resize, and the letter shapes it has drawn take at most 8 MiB. New Article test page, linked from Start.
- **Own engine tab life (Windows, development builds):** zoom commands in an own-engine tab, Ctrl with the wheel included, show "Zoom is not available for own engine test pages yet". A hidden own-engine tab keeps its page process, and never sleeps, but gives up the memory of its picture in the browser and in the page process; shown again, the same page process draws it where it was, and on a tab switch the page before stays in front until then (at most half a second).
- **Own engine links and history (Windows, development builds):** a click on a link in a test page opens that test page in the same tab, with its address and its own title, and Back and Forward return to where each page was scrolled to. The page process only reports the address; the browser opens it if it is exactly a shipped test page's and otherwise shows "The own engine opens only test pages for now", never opening it in the system engine. The loading indicator runs until the page's first picture, and Stop ends a load before then. Reload keeps the scroll position. The browser keeps the list; the page process knows only the page it shows.
- **Own engine scrolling and resizing (Windows, development builds):** test pages scroll with the wheel (following Windows' setting for lines per notch), the arrow keys, Page Up, Page Down, Space, Shift+Space, Home and End, and keep their place when the window or the display scale changes. The page area takes the keyboard when it is clicked, when its tab is selected and when the browser window comes back to the front; the browser's shortcuts come first and never reach the page. After a resize the last picture stays where it was, unstretched, with the page's own background colour around it until the new one arrives. The page process is sent keys and typed text as separate checked messages, with pointer moves and wheel turns merged while it is busy, and reports how far the page is scrolled.
- **Own engine hangs and memory (Windows, development builds):** the browser asks an own-engine tab's page process once a second whether it is still there. When it has not answered, or not sent a picture it was asked for, within 5 seconds, its last picture is dimmed and the toolbar asks "This page isn't responding" with Wait (another 5 seconds) and Close page, which shows the stopped page for a hang. A page process is limited to 1 GiB of memory: its own by its job, and its own plus shared memory by the browser's reading once a second; either ends it with the "over 1 GiB" stopped page. Both write only a code to the local diagnostics record.
- **Own engine stopped page (Windows, development builds):** when an own-engine tab's page process crashes, sends something a correct page process never sends (a message of the wrong kind, length, order or process number, text that is not UTF-8, or a picture for a size the browser never set), cannot be locked down, or the engine stops the page because its structure broke, the tab shows a stopped page the browser draws itself with one sentence for the cause and writes only a code to the local diagnostics record. A page process that cannot be started now gives such a tab instead of an error notice. Reload always starts a new, fully locked-down page process; there is no automatic restart and no fallback to the system engine. The page program has a misbehaving mode for tests (crash, bad message, picture that does not fit, message out of order, broken structure), built only into test builds.
- **Own engine test pages (Windows, development builds):** Settings > System > Own engine (experimental), off by default and absent from public releases, adds Own engine test pages to the Menu's New group in normal windows. It opens a tab in which the own engine draws the Start test page in its locked-down page process, in an area placed and stacked like a website's view. The address shows `rust-browser:test/start` and cannot be edited; an address sent to it anyway opens in a new tab with the system engine. Own-engine tabs are saved with the session and come back while the switch is on; with it off they are left out at the next start, and 0.23.0 opens a new-tab page in their place. The test pages moved to `engine/pages/` and gained Start. The ZIP and Setup now include `rust-browser-page.exe` and the Liberation fonts' licence. Websites and the system engine are unchanged.
- **Own web engine (in progress):** the `engine/` package reads HTML with the standard's tokenizer and tree builder, which pass the html5lib tokenizer tests and the web-platform-tests tree tests apart from the listed exceptions, reads style sheets and works out each element's style through selectors and the cascade, and draws a page headlessly. A page is read as UTF-8 without its byte order mark; elements nest at most 512 levels (deeper ones follow the deepest instead of going inside it), and reading stops at 2 million nodes. On Windows, the page program (`page/`) runs it in a locked-down page process (LPAC without capabilities, Win32k disabled, no child processes, confirmed by a file it must be refused) and sends back pictures through memory the browser made, which the browser checks and copies; `page-bridge/` holds the messages between them, and the only `unsafe` code besides the window that shows an own-engine tab's pictures (`src/page_area.rs`).
- **Black theme:** a fifth theme for OLED screens, in Settings > Appearance and the new-tab page's Customize page. Every surface of the browser's own interface is pure black, with neutral grey edges and Dark's text and amber signal; the Windows title bar and the profile picker follow it. Websites look as before. In Black, the Dusk and Panels new-tab backgrounds look like Plain.
- **Fix:** switching tabs, opening a new tab and opening or closing a panel such as Settings no longer flash white on Windows or black on Linux. On Windows: For a frame or more, no view covered the page area and the window's own white background showed: a view just made visible appears only with its next frame, while a hidden one disappears at once. The window is now painted in the theme's surface colour, and the page you leave stays in front of the one you switch to for 50 ms while that one draws, so a switch shows the new page about 50 ms later but never anything in between. No extra page is kept in memory. On Linux, WebKit draws a view it shows again black until its next frame (30 to 90 ms), and the new-tab page and History flashed the same way: for 120 ms after the views change (350 ms when the History or tab column is first built) a copy of what the window showed stays over it while WebKit draws, a picture on the X server and not a web view, so memory use is unchanged there too; the views underneath still take the mouse and the keyboard.
- **Dependencies:** `rusqlite` 0.44.0 (bundled SQLite 3.55.0) and `wry` 0.57.4. Dependabot leaves seven other updates alone until `wry` moves to the newer `windows` and glib releases.

## 0.23.0 (published 2026-11-27)

- **Release:** the first release with Linux packages. The release workflow (now named Release) builds the Ubuntu/Debian `.deb` and the Arch Linux package from the approved tag beside the Windows Setup and ZIP, installs each in a clean Ubuntu 24.04 or Arch container and checks it, and attaches all nine files (`rust-browser-v0.23.0-linux-amd64.deb`, `rust-browser-v0.23.0-arch-x86_64.pkg.tar.zst` and their `.sha256` files beside the five Windows files) only when published by hand. The installer's upgrade check now starts from the published v0.22.2 (`b4536e7`) instead of v0.21.0. Release notes: `release-notes/v0.23.0.md`.
- **Fix:** what you type in the address field stays while the suggestion list is open. On Windows, opening the list briefly took the keyboard from the toolbar, which ended editing, so a background update such as a page title could put the page's address back over your text.
- **New-tab page:** a large clock with a greeting and the date above the search, a centred row of site tiles (your favorites, then the sites you visit most, ten in all), recent pages as cards, and new backgrounds: four drawn wallpapers (Aurora, Dunes, Horizon, Contours) in a dark and a light version for the themes, and **Your picture**, a PNG, JPEG or WebP of up to 6 MB chosen with Choose picture… and kept in the profile folder. Nothing is downloaded. The search button now sits inside the search field.
- **Address suggestions:** the address field completes a site you have visited as you type, with the added part selected, and a list under it shows what Enter does (open, search) and up to six matching pages from your history and bookmarks, ranked by how often and how recently you visited them. Up, Down, Enter, Escape and clicks work as in other browsers. Suggestions come only from the local library; nothing typed leaves the device before Enter.
- **Fix (Linux):** history saves each page's title. A visit was saved when the page finished loading, with the tab's title at that moment, which was often empty or still the previous page's ("New tab").
- **Fix (Linux):** the address field shows its highlight ring and a blinking caret when you click it or press Ctrl+L, as on Windows, and so do the new-tab search field and other fields in the browser's own pages. GTK never learned that the browser's views had the keyboard, so WebKit drew them all as if their window were in the background.
- **Linux packages:** the source now builds an Ubuntu/Debian package (`.deb`, with cargo-deb) and an Arch Linux package (`packaging/linux/arch/PKGBUILD`, `rust-browser-git`, built from the latest main). Both install `/usr/bin/rust-browser`, a launcher with New window and New private window actions, and the browser's icon, and depend on the distribution's own WebKitGTK. CI builds both, installs each in a clean Ubuntu 24.04 or Arch container and checks it; they are not attached to releases yet.
- **Linux default browser:** when the browser was installed from a package, Make default browser uses the package's launcher instead of writing a second one; other copies now also get the browser's icon and a window class that matches the launcher.
- **Built-in ad blocker:** Rust Browser now blocks ads without any setup. On Windows it comes with the official uBlock Origin 1.77.2 (GPL-3.0, embedded unchanged and checked against its published SHA-256), added on first start and running with its own panel under the shield. On Linux it downloads hBlock's list of about 420,000 ad, tracking and malware domains, prepares it as WebKit filters (about 15 seconds, about 130 MB) and downloads it again weekly or with Update list now. It is on by default, including for existing profiles; turning it off in Settings > Extensions, or removing it, keeps it off.
- **Private windows (Windows) run extensions:** the built-in uBlock Origin and the extensions you added and left on now run in private windows too. WebView2 never runs extensions in its InPrivate mode, so a private window's pages now use an ordinary WebView2 profile in that window's temporary folder: cookies, cache and site storage are written there while the window is open and removed when it closes (or at the next start after a crash). Linux private windows use the built-in blocker's list.
- **Linux, built from source:** Rust Browser now runs on Linux with WebKitGTK through Wry (X11, or XWayland on Wayland), with the same toolbar, tabs, windows and private windows, library, bookmark import, downloads, site permissions, sleeping tabs, profiles and launch picker, data clearing, local diagnostics and links handed from a second launch as on Windows. There is no Linux release yet; see "Linux (from source)" in the README.
- **Linux ad blocking:** the same unpacked extension folder (such as uBlock Origin Lite) adds its declarative blocking rules as a WebKit content filter, with a per-site switch in the shield's panel. WebKitGTK cannot run extensions, so there is no extension panel and no blocked-request count.
- **Linux passwords and form filling:** saved in the desktop keyring (Secret Service, through the new `libsecret` dependency), offered for saving after a sign-in, and filled only when chosen from the key button in the address field.
- **Linux default browser:** Settings > System > Make default browser registers a launcher and sets it for web links.
- **Fix (Windows):** one click on a tab's close icon closes the tab. A click on the icon itself, rather than the space around it, started a tab drag, so the click selected the tab and closing took several clicks.
- **Fix (Windows):** Home shows the new-tab page on the first click. The tab took the address of the page it was leaving while the view was still switching, so the first Home showed a blank page.
- **Fix (Linux ad blocking):** a rule an extension limits to some sites now applies to requests made by those sites' frames, as in Chromium. Before, it applied to everything on those sites' pages, including other sites' frames on them (such as an embedded video), and not to those sites' own frames on other pages.
- **Fix (Linux ad blocking):** an address that puts an allowed site's name before an `@` (`https://allowed.test@ads.test/`) is no longer let through by that site's allow rule.
- **Fix (Windows):** opening a private window while another browser process starts no longer risks removing the new window's temporary folder before the window takes it.
- **Fix (Windows):** when a private window of an earlier build still uses the built-in uBlock Origin's files, a newer build keeps using that copy until a later start can replace it. Before, the built-in ad blocker was not turned on in that session.
- **Shared code:** the profile start decision, the picker page, extension manifest reading and the view layout moved out of the Windows-only code; Windows behaves as before.

## 0.22.2 (published 2026-11-23)

- **Release:** the same browser as 0.22.1, which was tagged but not published: its publishing run stopped when `native_newtab_tiles_and_background` failed once and passed on a re-run. That test and `native_profiles_switch_add_edit_and_delete` now wait for the browser's state instead of fixed delays, and the tile test's timeout reports what it saw (#73). No change to the browser itself.

## 0.22.1 (tagged, not published)

- **Security:** `cookie` (a Wry dependency) is upgraded to 0.18.3 in `Cargo.lock` for RUSTSEC-2026-0594, private cookie nonces that can repeat in processes that fork. The advisory was published while the `v0.22.0` tag build was running, and its `cargo audit` step stopped that build, so v0.22.0 was never published and its changes ship as 0.22.1 with `release-notes/v0.22.1.md`.
- **Release candidate:** first prepared as 0.22.0; the installer's upgrade check now starts from the published v0.21.0 (`c7c9e15`) instead of the unpublished v0.20 build.
- **Fix:** the address field's menu (Cut, Copy, Paste, Select all) opens as a dropdown at the pointer, below the toolbar, instead of inside the toolbar view, which had become shorter than the menu and cut it off. Moving focus into it no longer resets the typed address.
- **Fix:** tabs down the side are 36 pixels tall again. Since the equal-width tab strip (#63) gave every tab a 240-pixel flex basis, each row in the vertical tab column was 240 pixels tall.
- **Security:** `url` is upgraded to 2.5.9 (and `Cargo.toml` now requires at least 2.5.9) for RUSTSEC-2026-0592, a stack overflow in `Url::origin()` on deeply nested `blob:` URLs that a web page could supply.
- **Fullscreen is the page alone:** a video's full-screen button (or any HTML fullscreen) now fills the whole screen with the page; the toolbar, tab column and library are hidden until Escape or the page leaves fullscreen. For the first four seconds a notice at the top names the site and says how to leave ("www.youtube.com is now full screen - Press Esc to exit"). Full screen covers the whole monitor even from a maximized window; before, a maximized window stopped above the taskbar. Before, the toolbar also stayed on screen.
- **The blocker's own panel:** clicking the shield opens the ad-blocking extension's own toolbar panel (uBlock Origin Lite: the per-site filtering mode, from off to complete, Remove an element, Create a custom filter, Report an issue) under the shield, acting on the current page. It closes on Escape, a click elsewhere, a second click on the shield or a tab switch; a website it opens arrives in a new tab. Right-click the shield for the previous details dropdown. A new `open_extension_popup` command backs it. Extension pages such as the dashboard do not open yet.

- **Resize from every edge:** drag the left, right or bottom edge (or a bottom corner) of a restored window to resize it, as in other Windows apps. Before, only the top edge resized it, because the page covered the other edges. Windows supplies the invisible resize borders; a maximized or full-screen window is unchanged.
- **Bookmark menus:** right-click a bookmark or folder on the bookmarks bar or in a folder's dropdown (or Shift+F10 on it). A bookmark opens in a new tab, window or private window, and can be edited, deleted, copied, or have a bookmark or folder added beside it. A folder opens all its bookmarks in tabs, and can be renamed, deleted (after a confirmation; nothing inside is deleted) or have a bookmark or folder added inside it. New `open_saved_tabs`, `open_saved_window` and `open_saved_private` commands back it, and bar links now carry their folder.
- Fourth chrome critique follow-up (27/40):
  - **Address line:** while a page loads, the badge keeps its round shape and turns a quiet arc (still with reduced motion) instead of widening into a "Connecting" pill, so the address no longer jumps on every load.
  - **Tab gestures:** middle-click closes any tab, pinned ones included. Right-click a tab (or Shift+F10 / the Menu key on it) for Duplicate, Pin or Unpin, Move left or right, Close tab, Close other tabs and Reopen closed tab; the menu acts on that tab, not the selected one. New `pin_tab`, `duplicate_tab` and `close_other_tabs` commands back it.
  - **Menu:** Reopen closed tab joins This tab; Profiles… and Extensions… open Settings at those sections. Move tab left and right moved to the tab menu (their shortcuts are now in the shortcut list).
  - **Shield:** a plain outline without the check mark, so it no longer reads as a verdict on the site beside the lock.
  - **Tab strip:** the selected tab keeps at least 120px and is scrolled back into view when the scroll arrows appear; narrow sleeping tabs drop the moon; keyboard focus rings the whole tab card, clear of the signal rule.
- Third chrome critique follow-up (27/40):
  - **Tab strip:** tabs share the strip equally (up to 240px, shrinking together to 64px before it scrolls), so a page changing its title no longer moves the other tabs. After closing a tab with its close button, tabs keep their width until the pointer leaves the strip. Long titles fade out instead of ending in an ellipsis; a narrow inactive tab shows its close button on hover. Pinned tabs are icon-only cards without a close button. The selected tab's accent line stops short of the rounded corners, a hairline separates the strip from the toolbar, and the close button is a drawn icon.
  - **Tab list:** the all-tabs button is a down chevron next to +, away from the window's Minimize button.
  - **Address line:** an encrypted page shows a quiet lock without the word or filled pill, which are kept for Not encrypted, failures and browser pages. The field's border meets 3:1 contrast in every theme.
  - **Shield:** shown only once an extension that can block requests is added, and never in private windows. It reads in the text colour with a grey count instead of the accent colour, and its panel no longer says "WebView2".
  - **Bookmarks bar:** folder icons match site icons in size and colour, letter monograms are borderless, and All bookmarks has its own library icon behind a divider.
  - **Menu:** a New group comes first (New tab, New window, New private window, Reopen closed window); Move tab left and right follow Pin and Keep awake.
  - **Profiles:** the profile button appears once there is more than one profile. In a narrow window it and Menu stay at the right edge.
  - **Fix:** a tab whose page has no icon now shows the default globe from the start.
- Second chrome critique follow-up (27/40):
  - **Profile switching:** the profile dropdown marks profiles already open in another window ("Open in another window"; the action switches to that window) and Up and Down move between profiles.
  - **Settings honesty:** while Settings or another full panel covers the page, the toolbar reads "Browser page" and shows the panel's name, the star and shield are disabled, and Settings no longer reports on whichever tab was active.
  - **First run:** "Show bookmarks bar" explains that the bar appears once you bookmark a page.
  - **Plainer Settings:** one-sentence Clear browsing data introduction (and it says this profile's other windows stay open), "Saved tabs for next time", a plain private-window explanation, and the diagnostics record behind "Show recorded events".
  - **Consistency:** one focus rule for every dropdown (menus their first item, the star its field, the others their heading), `openSettings` scrolls when Settings is already open, the shortcut list includes Ctrl+Shift+B, a lighter address tooltip, Exit set apart in the menu, and disabled Delete buttons in Disabled Grey.
  - **Fix:** reopening a dropdown right after closing one no longer closes it again (the page focus from the first close was taken as a press on the page).
- Release metadata states the library database schema the build actually uses (5).
  The v0.21.0 metadata file (`rust-browser-v0.21.0-windows-x64-release.json`) says
  `profile_library: 3`, a value hard-coded since v0.15 that the producer and the
  verifier both still expected; nothing reads it apart from the verifier, and the
  v0.21.0 notes and INSTALL_WINDOWS.md describe the schema 5 migration correctly. A
  test now ties both scripts to `library::SCHEMA_VERSION`.

## 0.21.0 (2026-11-19, the first published release)

- Chrome critique follow-up (critique 27/40):
  - **Shield:** the shield no longer draws its check mark when no extension can block requests; off is an empty outline.
  - **Profile colours:** swatches are true 24px circles with a chosen ring that coexists with focus, and avatars and swatches keep their colour in Windows high contrast. The eight colours were retuned so none matches a theme's signal or error colour (Light's cobalt and crimson were reused before), with a test; profile lists saved with the old colours still load.
  - **Profile management:** rows explain why a profile cannot be deleted and disable Delete while it is open in another window. The profile dropdown focuses its heading, and its Add profile opens the editor instead of creating a profile at once.
  - **Settings:** a centred 760px column, sections separated by space (no doubled rule under the section bar), one-sentence explanations with details behind disclosures, plainer wording ("Reopen your tabs next time", "Each rule covers one site and one permission"), and Default browser and Diagnostics grouped under System.
  - **Copy:** Exit says what happens to tabs in the menu itself. The unclean-exit notice is in plain words. "Settings > Extensions" no longer breaks across lines, and interface spelling is US throughout.
- Profiles: separate profiles for different people or roles, each with its own
  sign-ins, cookies, history, bookmarks, passwords, extensions, tabs and settings,
  running in its own process and folder (`profiles\<id>` inside the existing profile
  folder, which stays the Default profile). A profile button left of the menu
  switches to or adds profiles; Settings > Profiles renames, recolours and deletes
  them (deleting asks first and refuses open profiles and Default). A "Who's
  browsing?" picker opens at launch when there is more than one profile; links from
  other apps open in the profile used last. New `--profile=<id>` launch option.
- Live page behind dropdowns: the menu, star, shield, site information, permission
  prompt and bookmarks-bar folders no longer freeze the page behind a still image.
  The page keeps playing and updating while a dropdown is open; the toolbar view is
  clipped to the chrome and the dropdown and raised above the page, and pressing the
  page closes the dropdown. The selected tab's title is no longer bold.
- Bookmark icons and flush window controls: bookmarks now persist validated raster
  `data:image/...` site icons in SQLite (schema 5), importing `ICON` data URLs from
  Firefox, Chrome and Edge HTML exports (and backfilling missing icons on existing
  bookmarks when re-importing), learning live favicons from WebView2 when bookmarking or
  visiting saved sites in normal windows, and rendering a letter monogram chip instead
  of a generic globe placeholder when no site icon is stored yet across the bookmarks
  bar, folder dropdowns and the Bookmarks panel. Browser windows now merge the tab strip
  with the window frame (`with_decorations(false).with_undecorated_shadow(true)`),
  removing the separate `Rust Browser 0.21.0` title bar and placing `46x36` Minimize,
  Maximize/Restore and Close controls flush with the top-right edge across horizontal
  tabs, vertical tabs and `New tab + library` while keeping Aero Snap, drag, top-edge
  resize, double-click maximize and the native system menu.
- Chrome harden, audit, layout, clarify and polish pass: Bookmarks, History and
  Downloads now open side by side with the new-tab page instead of staying hidden
  behind `toolbar`; narrow address bars collapse subdomains before the registrable
  domain tail and preserve `/` before query strings; the bookmark star fills in the
  theme's accent colour when the active page is saved; bookmark, folder and new-tab
  favorite forms validate inline with warning icons and `aria-invalid` while keeping
  typed input intact; `Menu > Keyboard shortcuts` expands at full readable height
  without flex crushing; dropdown panels declare `role="dialog"`, active permission
  prompts set `aria-modal="true"` with `Tab` focus containment and a single 2px
  signal border, bookmarks-bar folders support Arrow/Home/End keys, and history day
  groups use `h2` headings; `#chrome` carries a 1px bottom hairline at idle, Settings
  adds section dividers and disables `Sleep after` when tab sleeping is off, new-tab
  favorite cards condense into single-row tiles with quiet `×` remove buttons, `Exit`
  tooltips reflect private and restoration state, and `F7` copy clarifies `focus
  webpage`.
- Chrome polish pass: input placeholders use `--secondary` across all four themes for
  WCAG AA contrast; active permission prompts hide static connection details inside the
  site dropdown, disable Allow during the 500ms double-click guard, and count down only
  in the final 10 seconds; panel headers and the Settings section bar stay sticky with
  an `aria-current` active-section cue and a `68ch` prose cap; New tab (`Customize
  page`, `Add favorite`) and Bookmarks (`New bookmark`, `Folders`) collapse secondary
  forms until needed, and `Remove folder…` uses the confirmation dialog; pointer tab
  dragging highlights the insertion edge, `Keep tab awake` shows `Off`/`On`, overflowing
  bookmarks-bar items show `All bookmarks (+N)`, history date filters match local
  calendar days, Clear browsing data groups site data separately from saved credentials
  and sessions without echoing global notices, and error notices in normal windows offer
  a quick `Diagnostics` button.
- Polish: the tab scroll arrows show only while the tabs overflow the strip (the
  all-tabs list stays); in the tab column, + New tab lines up with the tab titles and
  the selected tab is marked by a short rounded bar instead of a rule that bent around
  the row's corners; a favourite's Remove is quieter than the favourite; the
  bookmarks bar keeps the 4px spacing scale; comments that still described the old
  menu sidebar are corrected.
- Library and Clear browsing data: history search filters as you type (the Search /
  refresh button is gone) and the dates sit behind Filter by date; visits are grouped
  by day and show the time without seconds; a bookmark's or visit's whole title opens
  it, with quiet New tab, Edit and Remove actions. The history description is in plain
  words. Clear browsing data opens with a short lead and puts its caveats behind "What
  clearing keeps and what it cannot do". Destructive buttons are in the error colour,
  and every confirmation (clear data, clear history, clear diagnostics, stop restoring
  tabs, revoke a permission, remove an extension) uses the browser's own dialog
  instead of Windows' plain box: it lists what will be cleared and what is kept,
  names the action on its button, and starts on Cancel.
- Notices under the toolbar and in Settings were always in the error colour, so
  "Extension added" looked like a failure, and long ones were cut to one line. A
  completed action or progress (an extension added, switched or removed, a window
  closed, bookmarks imported, data cleared without a failure) now shows in the text
  colour with an information icon; problems keep the error colour with a warning
  icon. Anything not marked as information stays an error. Notices wrap to two lines
  (the tooltip still has the full text), and the dismiss button is a drawn icon.
- Menu (⋮): its 19 items were one flat list. They are now labelled groups (This page,
  This tab, Library, Windows, then Settings, Keyboard shortcuts and Exit), each item
  shows its shortcut at the right, and zoom is one row (− 100% +) that shows the
  current percentage. Screen readers hear real menu items (Keep tab awake as a
  checkbox), and Up, Down, Home and End move through them; Tab still works.
- Settings: the panel that held every preference was called Privacy & security. It is
  now Settings, with links to its sections at the top: Appearance (theme, new-tab
  background, tabs down the side, bookmarks bar), Search (moved out of the menu),
  Background tabs, Privacy & security (this site's connection, history and sessions,
  passwords and forms, remembered permissions), Extensions, Clear browsing data,
  Default browser and Diagnostics. The menu item is Settings; the site-information
  dropdown's Privacy & security button and the shield's Manage extensions open their
  sections. The theme and background are no longer only on the new-tab page.
- Website permission requests open as a dropdown under the site-information badge,
  over the page that asked, instead of replacing the page with Privacy & security.
  The dropdown names the site and what it wants in plain words, shows how long is
  left before the request is denied, starts keyboard focus on Don't allow, and
  ignores Allow for its first half second (a double-click cannot allow by accident).
  Closing it in any way answers Don't allow for that request only. After an answer
  the page stays shown. Remembered rules in Privacy & security now read "Camera ·
  Allowed" instead of the internal names. An open dropdown now takes keyboard focus
  even when it opened without a click, so Escape reaches it.
- Dropdowns: the menu (⋮), the site-information badge, the star, the shield and each
  bookmarks-bar folder open a dropdown under their button instead of a sidebar, a
  full page, the library column or a panel that pushed the page down. While one is
  open the page behind it is a dimmed still image. The star (and Ctrl+D) saves the
  page and lets you rename it, move it or remove it from its dropdown; a folder lists
  its subfolders and bookmarks, and subfolders open in the same dropdown.
- The status line under the toolbar ("Ready") is gone. Loading shows in the progress
  bar and the reload/stop button, connection errors on WebView2's own error page, and
  failures are still announced to screen readers.
- Library query results gain `menu` (a folder's contents) and `page_bookmark`;
  `Filter` gains browser-only `menu_folder` and `page`.
- Bookmarks bar under the address line in normal windows (Settings > Appearance >
  Show bookmarks bar, on by default). It shows the bookmarks in a top-level
  Bookmarks bar / Bookmarks Toolbar / Favorites bar folder (where imports put the
  other browser's bar), then unfiled bookmarks, then folders; a folder opens a
  dropdown listing it. Imported bookmarks show without importing again.
  An import names a translated bar folder "Bookmarks bar". New optional settings
  field `bookmarks_bar`; library query results gain a `bar` list.
- Shield at the end of the address line. Its dropdown shows which of your extensions
  ask to block requests, which do not, and how many requests were blocked on the current page, read from WebView2's own
  network events. It does not say which extension blocked a request, does not count
  requests inside frames from other sites, and cannot turn blocking off for one site;
  the panel says so. Counting runs only in normal windows while an extension is added
  and Privacy & security > Extensions > Count blocked requests (on by default) is on;
  off removes the listener from every page.
- Bookmarks, history and downloads open in a library column at the right, beside the
  page, which stays usable (Ctrl+Shift+B, the menu, Ctrl+Shift+O, Ctrl+H, Ctrl+J).
  Drag its edge or use the arrow keys on it to resize it (260 to 640 pixels); its
  width lasts for the window and session. Privacy & security stays a full panel.
- Bookmark folders can contain subfolders. Import keeps the exported hierarchy,
  folder controls show the full path, and existing flat library databases migrate
  transactionally to schema 4.
- Pre-1.0 Rust library API change: `Action::SaveFolder` now accepts a parent ID, and
  bookmark-import `Entry.folder` is a full path (`Vec<String>`); downstream callers
  using these types must update.
- The native title bar and border follow the selected toolbar theme where Windows
  supports custom caption colors. Button hover and press feedback is briefly animated
  and disabled for reduced-motion preferences.
- Settings > Appearance > Show tabs down the side (off by default): the tab list moves
  to a column at the left of every open window, with the same actions, dragging,
  pinned tabs, keys (Up and Down too) and names for Narrator. Private windows follow
  it read-only.
- New-tab favourites are tiles with the site's icon, saved when you visit the
  favourite's page, or the first letter of the title. The new-tab page has an optional
  background (Plain, Dusk, Glow, Panels) drawn from the theme's own colours.
- A page in fullscreen keeps the toolbar but takes the room of the tab column and the
  library.
- New optional settings fields (`vertical_tabs`, `newtab_background`, `count_blocked`,
  a favourite's `icon`, an extension's `blocks`); 0.20 reads files that contain them.
  Profile path and session format 1 are unchanged; SQLite library schema 4 migrates
  existing data.
- Draft release notes in `release-notes/v0.21.0.md`; nothing is tagged or released.
- Toolbar polish from a design audit: the keyboard shortcuts move to Menu > Keyboard shortcuts and the address field's
  tooltip; reload and stop swap places while a page loads; the all-tabs list is an
  icon button; the pin, loading, sleep, warning and tab-scroll symbols are icons from
  the toolbar's own set; tab tooltips put the state on its own line; disabled
  controls change colour instead of only fading; buttons show a pressed state;
  spacing is on a 4px scale; "Private window" is no longer in capitals.
- The v0.20.0 release notes and RELEASING.md are kept as drafts: the first release is
  postponed until the owner decides.
- Going back to the start of a tab that began as the new-tab page (with Back or
  the mouse's back button) shows the new-tab page again instead of a blank
  `about:blank` page that kept the previous address; Forward returns to the page.

## 0.20.0 (not released; the first release was postponed)

- New layout: tabs are cards with the page's icon, title and close button, the
  selected card joined to the toolbar; + follows the last tab. The toolbar row has
  icon buttons for back, forward, reload or stop and home, the address line with a
  site-information badge and a bookmark star, an extension button, and a single
  Menu (⋮) holding every other action (it replaces More, and now also holds the
  search engine choice). The Go button is gone; Enter still opens the address. Icons
  are drawn for this project. The normal Windows title bar is kept.
- Browser extensions: Privacy & security > Extensions adds an unpacked extension
  folder you downloaded, lists your extensions, turns them on or off and removes
  them. uBlock Origin Lite works for ad blocking (see README). Extensions never run
  in private windows or the toolbar, and Rust Browser never downloads them.
- Fixed: since 0.18 the status line, the "Connecting" and "Loading" text and the
  window-title separator showed garbled characters instead of the middle dot,
  ellipsis and dash.
- Window titles and tab tooltips separate their parts with " - " (for example
  "Private - Example Domain"), and no user-facing text uses an em dash (tested).
- Fixed: the toolbar's own profile could keep form entries saved before 0.19, when
  WebView2 had autofill on in the address field. They are cleared once on upgrade;
  saved passwords and website form data are not touched.
- Release preparation: release notes for v0.20.0, RELEASING.md with the owner's
  release steps, and a release workflow that runs every CI suite and publishes only
  the reviewed notes. Builds remain unsigned.
- Installer upgrade tests now start from a real 0.19 installation. Profile path,
  session format 1 and SQLite schema 3 are unchanged; new settings fields are
  optional and older versions ignore them.

## 0.19.0 (unreleased)

- **Form autofill is now off by default.** WebView2 turned general autofill on by
  itself in content views and in the toolbar; it is now off until you turn it on.
- Privacy & security has two new switches, "Offer to save passwords" and "Fill in
  forms automatically", both off for new and existing profiles. They use WebView2's
  own password saving and autofill and apply at once to every open tab, and to new
  tabs, windows, popups and pages rebuilt after an engine restart. Private windows
  and the toolbar never save passwords or form data.
- Clear browsing data has two new choices, "Saved passwords" and "Autofill data",
  unchecked by default. Clearing history never removes passwords.
- Bookmarks can be imported from an exported bookmarks HTML file (Firefox, Chrome or
  Edge) with More > Bookmarks > Import from file. The file is read as untrusted
  text with strict limits; only http and https addresses are imported, duplicates
  are skipped, nested folders become top-level folders, and the import is all or
  nothing. Passwords cannot be imported (WebView2 offers no way to).
- Fixed: when saving every window would pass the 1 MiB session limit, all other
  windows were left out silently. Now the least recently focused windows are left
  out one at a time until it fits, and a notice names them once.
- Private vulnerability reporting is enabled: use the Security tab's "Report a
  vulnerability".
- Installer upgrade tests now start from a real 0.18 installation. Profile path,
  session format 1 and SQLite schema 3 are unchanged; the two new settings fields
  are optional and 0.18 ignores them.

## 0.18.0 (unreleased)

- Several normal windows on one profile: Ctrl+N, More > New window and a second
  launch with no link open a window on the new-tab page, up to 8. A ninth request
  shows a notice. Each window has its own tabs, toolbar, closed-tab list, taskbar
  and Alt+Tab entry; the profile, downloads, history and settings are shared.
- Links from other apps go to the most recently focused window, which comes to the
  front.
- Closing one window closes only that window; its pages are destroyed after the
  usual retirement delay. More > Reopen closed window brings back its tab
  addresses and pins until the browser exits. Closing the last window or
  More > Exit ends the browser.
- Every open window is saved and restored at the next start, also after a crash.
  Session format 1 keeps the focused window in its existing fields and adds an
  optional `other_windows` list (at most 8 windows, 64 tabs each), written only
  when more than one window is open. 0.17 reads the file but restores only the
  focused window; see INSTALL_WINDOWS.md before downgrading.
- An engine restart rebuilds every window; data clearing closes other windows and
  waits for every retired page; a toolbar failure is recovered in its own window.
  Only the selected tab of the focused window may show a permission prompt.
- Fixed before release: handling a focus change by moving focus into the page made
  several windows hand focus to each other forever, and restored windows took focus
  as they loaded, so the wrong window ended up in front; and More > Exit could save
  another window as the main one when Windows activated it during shutdown.
- Native suites cover routing, the limit, close, reopen, hand-off, engine restart,
  toolbar recovery, clearing with retired pages in two windows, and restore after a
  normal exit and after a killed process. Installer upgrade tests now start from a
  real 0.17 installation. Profile path and SQLite schema 3 are unchanged.

## 0.17.0 (unreleased)

- Rust Browser can be chosen as the Windows default browser. Setup registers it for
  your user (http and https only, no elevation); a new Privacy & security button
  opens Windows Default apps on its page, because Windows asks the user to choose.
  The portable ZIP registers nothing. Uninstall removes only what Setup added.
- Links from other apps open in Rust Browser. The command line is parsed strictly:
  the registered form takes everything after `--single-argument` as one link, only
  explicit http and https links are accepted, and unknown options, invalid text and
  unsafe links are refused with a message. Fixed: an argument that was not valid
  Unicode crashed startup, and unknown options such as `--disable-web-security`
  were silently ignored.
- Starting Rust Browser while it runs now hands the link (or a new-tab request) to
  the running window instead of showing "already running". The channel is private
  to the user and Windows session, protected against impersonation and squatting,
  size and rate limited, and can only ask to open links. See SECURITY.md.
- The address field has Cut, Copy, Paste and Select all on right-click or the menu
  key. Paste inserts plain text only, on one line, at most 8,192 characters.
- Multiple normal windows were not included in 0.17; they arrived in 0.18.
- Installer upgrade tests now start from a real 0.16 installation. Profile path,
  session format 1 and SQLite schema 3 are unchanged.

## 0.16.0 (unreleased)

- Add WebView2 find and print preview to the keyboard and More menu. Transfer
  focus to content before preview so it can receive keyboard input.
- Enable content zoom, show the live percentage/reset away from 100%, and add
  keyboard/menu controls. Keep zoom out of session format 1 and SQLite schema 3.
- Keep native browser tools disabled on the trusted toolbar and reject page
  operations on local browser panels. Preserve AltGr and the pin shortcut.
- Tag toolbar failure events by view, ignore retired views, and admit its terminal
  alert once per window. A reported hang gets a five-second local health grace
  and the existing bounded recovery; arbitrary hang detection is not established.
- Add native tool/boundary coverage and extend toolbar regressions, with eight
  compiled mutations rejected. Preserve the existing production checks.
- Record the owner's eight passes for the exact PR #21 acceptance build only.
  Keep static CRT opt-in and release-candidate status unapproved.
- Preserve the already merged #20 Actions pins and #4 base64 baseline without
  further dependency changes. Document why the hosted docs-only skip remains
  unverified on a PR containing code.

## 0.15.0 (unreleased, release candidate preparation)

- Add an opt-in static CRT investigation and direct/delay import inspection;
  production linking, runtime prerequisite checks and dependency versions stay unchanged.
- Prepare owner acceptance bundles with a separate installer identity, explicit
  disposable profile, executable hash verification and refusal of unsafe paths.
  Cover portable and installed startup/shutdown in CI without distributing test profiles.
- Cover cold process initialization before its image path is available; retain
  strict identity checks and the existing startup timeout.
- Separate technical qualification from tag/publication authorization. Prioritize
  Windows 11 x64 and review base64 #4 separately without changing the dependency.
- Recover the toolbar after its own WebView2 browser process or renderer ends.
  Previously pages could remain usable while tabs, address and menus stayed dead.
  Rebuild through the existing trusted toolbar builder, show a notice and limit
  recovery to three attempts within two minutes. No new web IPC capability.
- Repair installer-owned partial installations by recording ownership before copy,
  cleaning stale Setup temporaries and keeping the registered uninstaller after
  repair. Remove empty installer folders after uninstall. Two 32-case timing sweeps
  repaired all fresh/upgrade cases and preserved the disposable profile.
- Contain public-survey downloads inside the disposable profile; record download
  starts and permission prompts per visit. The 41-address survey and two nine-site
  burst-close runs found no engine exits, renderer exits, crash dumps or timeouts.
- Add native toolbar failure-recovery and keyboard/layout regressions. Add an
  optional foreground-guarded Windows UI Automation check. Emulation and UIA results
  do not establish screen-reader, physical IME or native mixed-DPI compatibility.
- Fix parallel diagnostic tests sharing a temporary directory.
- Classify the entire PR diff before CI. Only unpackaged Markdown-only changes
  may skip Windows jobs; ambiguity and packaged documents require all checks.
  Keep the stable aggregate and mandatory audit. Hosted skip behavior is not yet tested.
- Group scheduled Dependabot version updates monthly, limit one open PR per
  ecosystem and disable automatic rebasing. Existing dependency PRs remain owner decisions.
- Pin the installer upgrade fixture to verified v0.14 and retain cache isolation.
  Archive older checkpoints and add proposed release criteria and an isolated
  owner checklist. No release candidate is declared; no CRT/signing/updater or
  profile-format change is approved by these proposals.

## 0.14.0 (unreleased)

- Fixed a WebView2 browser-process crash (access violation) when a tab or the window
  was closed while some pages were visible, reproduced with the Microsoft sign-in
  page: 6 of 8 tab closes and 8 of 8 window exits before, 0 of 12 and 0 of 8 after.
  Closed tabs' views are now hidden at once and destroyed one second later; shutdown
  hides the window and exits after the same delay. Up to 64 closed views are held for
  the delay (initially 16): closing 17 or more tabs within one second, for example by
  holding Ctrl+W, or clearing browsing data with that many tabs open, destroyed the
  oldest early and crashed again (10 of 12 bursts with the sign-in page; 0 of 13 after).
- Added recovery when the WebView2 browser process ends for any reason: tabs are
  rebuilt and reloaded with their order, pins and selection. Previously every tab
  failed with `0x8007139F` until the browser was restarted. Restarts are limited to
  three within two minutes.
- Helper-process failures that WebView2 repairs itself (GPU, utility, frame) no
  longer mark a tab as failed. An unresponsive page shows a notice.
- HTTP 4xx/5xx pages are reported as the website's answer instead of "the page could
  not be loaded", and are no longer counted as navigation failures.
- An unreachable or unresolvable site keeps its real reason. WebView2 follows such a
  failure with a second navigation that aborts; that replaced the reason with
  "connection interrupted (status 9)". This was the open v0.12 `.invalid` finding.
- A navigation that becomes a download no longer marks the page as failed or adds a
  false navigation failure to local diagnostics. Navigation failures are written to
  diagnostics two seconds after they occur.
- A page link to `mailto:` or another non-HTTP(S) address shows a notice instead of
  marking the unchanged page as failed.
- Added Ctrl+Shift+T (reopen closed tab, in memory only), Ctrl+1–8/Ctrl+9, Ctrl+PageUp
  and Ctrl+PageDown, Ctrl+F4 and Alt+Home.
- Starting a second normal window for an open profile now says the browser is already
  running instead of reporting a startup failure.
- Added a manual public-website survey (`validation/site-survey.ps1`, with a
  `-BurstCloseFillers` option that closes many tabs at once), a native
  regression for all of the above, and a new local diagnostic event, `engine_restarted`.
- Installer upgrade tests now upgrade from the pinned v0.13 build. Repository-only
  links in packaged documentation are absolute and checked by the package test.
- Profile location, session format 1 and SQLite schema 3 are unchanged.

## 0.13.0 (unreleased)

- Added an unsigned per-user Inno Setup installer alongside the portable ZIP:
  Start Menu, optional desktop shortcut, HKCU Apps & Features and owned-file removal.
  No elevation request, runtime download, default-browser/protocol registration or updater.
- Preserved the existing profile path, session format 1 and SQLite schema 3. Installer
  refuses unowned/profile/reparse destinations, invalid versions, downgrades and running
  installed executables, including v0.12. Synthetic upgrade/uninstall/reinstall checks
  preserve sessions, pins, settings, library, permissions, opaque site data and downloads.
- Added source-owned multi-size globe branding in PE/window/taskbar/installer resources,
  a non-exclusive process-lifetime installer marker, and profile-free `--version` output.
- Added bounded unsigned release metadata and a non-executing manual integrity verifier.
  Signed update infrastructure remains blocked; matching hashes do not authenticate a publisher.
- Extended cached/parallel PR CI with actual pinned-v0.12 upgrade fixtures, installer tests,
  tamper/version/path failure checks and review bundles. Retained aggregate/audit/native
  gates, no duplicate feature pushes and manual publication approval/permissions.
- Documented install/upgrade/removal/recovery and signing limits. Clean-machine/Windows 10,
  mid-copy/power-loss recovery and cross-machine binary reproducibility remain unverified.

## 0.12.0 (unreleased)

- CI: pull requests, `main` and manual runs only (no duplicate feature-branch push
  runs); SHA-pinned dependency caching; parallel release build and packaging job;
  aggregate `CI result` check; pinned and cached cargo-audit 0.22.2 with a fresh
  advisory database. Measured warm CI wall time 144–202 s (previous median 458 s),
  dependency security under 30 s (previously 342 s). Cold runs cost more runner
  time. See CI.md.
- UI redesign ("graphite and signal"): the address line leads with a plain
  connection word (Encrypted, Not encrypted, Connecting, Not connected, Browser
  page) and shows the host in heavier Segoe UI Variable Display with the path
  muted; the overlay uses `URL.host`, so embedded credentials are never shown.
  Tabs are plain text with a signal-coloured rule under the active tab. Tab and
  library actions move into a More (⋯) disclosure, so the chrome is one row
  shorter. New palettes for Dark (graphite/yellow), Slate, Plum and Light
  (paper/cobalt); sliding loading bar (static with reduced motion); Windows
  high-contrast (forced-colors) styling; the "Normal" mode label and the new-tab
  panel title are visually hidden but kept for screen readers.
- Accessibility: assertive announcement of navigation failures; item-specific
  names for library/download/favorite/permission actions; focus moves to the
  heading of an opened panel; WCAG contrast test for all four themes; native
  checks of forced-colors and reduced-motion styling under media emulation. See
  validation/ACCESSIBILITY.md for the verified scope and manual gaps.
- Compatibility: controlled fixture now covers service workers, Cache Storage,
  structuredClone, AbortController and BroadcastChannel.
- Fixed false "connection interrupted" errors when a new address replaced a page
  whose navigation had not started yet: a superseded host load's late
  `NavigationStarting` no longer becomes the current navigation. Adds unit tests
  and a deterministic native same-turn regression.

## 0.11.0

- Intentionally advances production 0.8.0 to 0.11.0 after the v0.9/v0.10 research
  milestones. WebView2 remains the default; Servo and existing profile/storage
  formats are unchanged.
- Added bounded local application diagnostics with fixed categories/times/counts,
  asynchronous coalesced writes, inspect/confirmed-clear UI, corrupt-data
  preservation and best-effort unclean-exit notice. Private windows open no journal;
  no URL, arbitrary error payload, crash upload or remote telemetry is collected.
- Fixed Ctrl+Alt/AltGr interception and repeated native tab-action routing. Guarded
  navigation completion by native ID and distinguished explicit Stop/cancellation
  from stale completion and actual network/certificate failures.
- Fixed superseded blank-page aborts arriving before the replacement's starting
  event; focused unit/native/churn regressions preserve real connection failures.
- Fixed minimized-window tab activation reporting `E_INVALIDARG`: defer only focus
  until restoration, retaining visibility, resize and engine error handling.
- Fixed the intermittent hosted-CI loopback navigation failure in the test fixture
  server: Windows accepted sockets inherit non-blocking mode, so early reads failed
  with `WouldBlock` and dropped the request. Test-only; adds a regression test.
- Corrected benchmark process identity after reproducing PID reuse contamination;
  sampling/cleanup now validate creation times and export numeric fields only.
  The initial comparisons are withdrawn and replaced by an alternating-order
  corrected comparison (mixed results, no improvement claimed) and a clean
  30-minute synthetic churn soak.
- Added status-specific navigation recovery advice, Light chrome, stronger keyboard
  focus outlines, reduced-motion-aware loading progress and dismissible notices.
- Added controlled modern JavaScript/storage/SPA/cross-origin/TLS/native regression
  coverage and a daily-driver acceptance record separating automation from actual
  Windows GUI results and untested account/device/accessibility scenarios.
- Added Windows x64 version resources and an `asInvoker` manifest, GUI release startup
  feedback and static privacy-conscious panic/startup errors. Executables remain
  unsigned; no installer, service or automatic updater is installed.
- Added allowlisted portable ZIP/manifest/checksum packaging with metadata/path/profile
  safety tests, manual upgrade/removal instructions, and explicit manual GitHub Release
  publication after approved tagging. Tag pushes only create Actions package artifacts.
- Recorded matched baseline/current Windows resource/startup screening and a separate
  synthetic extended-stability procedure. These do not establish a general performance
  improvement or everyday-browser replacement readiness.

## v0.10 investigation

- Added fixed-target AppContainer/LPAC diagnostics for Winsock catalogs,
  services, system DLLs and privilege/resource boundaries, without extra
  capabilities or relaxed mitigations.
- Added explicitly scoped pipe handles, fixed numeric frames, protocol
  mutation tests, malformed/hung-worker rejection, live-IPC broker-crash
  recovery and measured resource limits in the experimental Windows job.
- Filtered administrative primary tokens before AppContainer creation;
  retained non-elevation assertions and verified the stronger launch on the
  hosted Windows runner after its initial fail-closed rejection.
- Documented the pinned WGL/offscreen rendering blocker. No real Servo
  renderer is contained; LPAC Winsock and general network policy remain open.
- Expanded key down/up/repeat and composition/cancellation fixtures, added
  a visible native-input observation panel, and recorded actual Windows
  input/resize/closure checks with explicit IME/DPI limitations.
- Recorded repeated synthetic worker/IPC and shared frame-callback samples.
  Kept WebView2, existing profiles/dependencies and package version 0.8.0.

## v0.9 investigation

- Documented the Windows Servo threat model, candidate broker/worker design,
  and blockers to permitting arbitrary content.
- Added synthetic AppContainer boundary and lifecycle probes with a separate
  Windows workflow and exact owned-profile recovery after broker termination.
- Added shared keyboard, pointer, composition capability, and device-scale
  fixtures with comparable script-to-frame timing endpoints.
- Added Servo IME event forwarding and unit regressions. Corrected converted
  wheel distances to use pixel units.
- Kept the production package at 0.8.0 while Servo containment remains unverified.

## 0.8.0

- Added an opt-in Windows Servo embedder with a pinned, separate source build.
- Rendered two local fixtures in one winit window with pointer, wheel, keyboard,
  resize, Back, Forward, and Reload support.
- Added fixture-only navigation and resource policy, disposable profiles, and
  checks for presentation, shutdown, and profile reuse refusal.
- Recorded Windows source-build costs, GUI validation, and the upstream sandbox
  and dependency limits. Normal browser tabs continue to use WebView2.

## 0.7.0

- Small engine-independent content navigation/event interface, used by the existing
  WebView2 adapter and covered by regular and native navigation regressions.
- Separate opt-in, digest-pinned official servoshell prototype with unique disposable
  profiles, controlled HTML/input/storage fixtures and a fixed HTTPS test target.
- Launcher/archive refusal and output-isolation tests plus loopback fixture tests in
  Windows CI, without downloading Servo or changing the production dependency graph.
- Official API/build/security research, repeatable source-build procedure, integration
  plan and measured capability/resource findings with explicit unavailable comparisons.
- WebView2 remains the only production engine; no Servo tab selector, browser profile
  migration, certificate bypass or native bridge is added to experimental content.

## 0.6.0

- Native linked popup tabs preserve opener relationships, profile/cookie sharing,
  `noopener`, and script-created tab closure. Runtime-marked non-user requests stay
  blocked; no external URI or certificate security boundary is relaxed.
- Conservative native upload/media/request protection, linked-popup safeguards,
  event-loop pause recovery and fullscreen integration with the origin toolbar kept.
- Actionable renderer-failure feedback and a native crash/reload regression.
- Interrupted first-save and corrupt-session recovery from validated temporary data;
  committed sessions take precedence and I/O errors do not reset profiles.
- Locked download staging leases and bounded empty-abandoned-folder cleanup when a
  destination is selected. Potential payloads and unrecognized/legacy data are kept.
- Process-kill/SQLite rollback, recovery and six native Windows regressions in CI.
- Controlled loopback upload/auth/media/WebRTC fixtures, an extended churn soak and
  repeatable interactive compatibility/accessibility procedures with explicit gaps.

## 0.5.0

- Best-effort native sleeping tabs, protected activity checks, Keep awake, configurable
  automation/delay and explicit resume failure/retry feedback; views are retained.
- Drag and keyboard tab reordering, pinned tabs, overflow selector/scroll controls,
  roving tab focus, selected/loading/sleep indicators and saved tab metadata.
- Local new-tab search, favorites, three themes, optional recent history and bookmark
  access, with ephemeral private settings and unchanged remote IPC restrictions.
- Deduplicate unchanged toolbar renders, window titles and session snapshots; preserve
  address drafts during background title updates and measure responsive chrome height.
- Native sleep/resume/race and local/private new-tab tests, added to Windows CI.
- Windows process-tree benchmark harness and documented v0.4/v0.5 measurements.

## 0.4.0

- Isolated private windows with verified WebView2 InPrivate mode, no history or
  session retention, and temporary profile cleanup on exit or later recovery.
- Origin-scoped camera, microphone, location and notification prompts, optional
  remembered decisions and revocation. Unknown and background requests stay denied.
- Confirmed browsing-data clearing for history, cookies/site storage, cache,
  sessions and permissions, with engine completion and partial-failure reporting.
- Separate normal session-retention preference and protection against stale writes.
- HTTP/HTTPS origin indicators and native blocking of external URI launches.
- Schema 3 permission storage and Windows native security regression checks.

## 0.3.0

- Bookmark manager: Ctrl+D, add/edit/remove, flat folders, search and open in current/new tab.
- Persistent searchable browsing history with titles/timestamps, date filters, duplicate
  coalescing, individual removal, confirmed clearing and a saved recording toggle.
- Query-string and credential URLs excluded from automatic history; fragments stripped.
- Bundled SQLite, background database ownership, transactional schema migrations and
  preservation of corrupt or newer-schema data.
- Native HTTP(S) downloads with destination folder picker, progress, terminal-state
  events, cancellation, collision-safe filenames and Open folder.
- Filename/path protections, atomic no-replace finalization, partial cleanup and a
  two-minute no-forward-progress safeguard; no automatic execution or application resume.
- Ctrl+H, Ctrl+J and Ctrl+Shift+O; existing tab/navigation/search shortcuts retained.
- Database, filesystem-safety and session-compatibility regression tests.

## 0.2.0

- Multiple independent WebView2 tabs with stable IDs and separate navigation state.
- Ctrl+T, Ctrl+W, Ctrl+Tab and Ctrl+Shift+Tab; clickable titles and close buttons.
- Google, DuckDuckGo and Bing search from the address bar with saved provider settings.
- Automatic restoration of tab URLs, order and active tab after restart.
- Bounded background session writes, atomic replacement, exclusive profile lock and
  preservation of invalid session files for recovery.
- Engine-independent tab/settings/storage modules and unit/integration regression tests.
- F7 now focuses the webpage; Ctrl+Tab switches tabs. The final tab closes to Home.

## 0.1.0

- Windows desktop window and isolated browser toolbar.
- Wry/WebView2 HTTP(S) rendering, address entry, back, forward and reload.
- Keyboard navigation, loading status and navigation error feedback.
- Separate engine adapter for future experimentation with Servo.
- Windows CI, dependency audit, Dependabot and version-tag release packaging.
