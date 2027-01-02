# Rust Browser

A desktop web browser. This glossary names the parts of the browser's own interface (the chrome), how people choose its look, and what it keeps for them.

## Appearance

**Theme**:
The colour set the browser's own interface is drawn in, chosen once per profile: Dark, Black, Slate, Plum or Light. A theme never changes how websites look.
_Avoid_: Skin, colour scheme, mode

**Black**:
The theme whose surfaces are all pure black, made for OLED screens; otherwise it is Dark.
_Avoid_: OLED, AMOLED, Midnight, true black

**Signal**:
The one colour a theme reserves for what needs attention: focus, the selected tab, a bookmarked star.
_Avoid_: Accent, highlight, brand colour

## Passwords

**Login**:
A site, a username and a password the browser keeps for a profile and fills in when asked. The interface calls the list of them "Passwords"; each row is one login.
_Avoid_: Credential, account, saved password (for the whole row)

**Stand-in**:
What a password field of an own-engine tab holds after a person chose a **login** for it: a mark that it is filled, without the password. The browser puts the password in only as it sends the form. A page's scripts read made-up text in its place.
_Avoid_: Placeholder (a field's hint text), fake password, token

## Engines

**Own engine**:
The web engine this project writes itself, from HTML to JavaScript. It is experimental until it is on par with the system engine.
_Avoid_: Rust engine, custom engine, the engine (alone)

**System engine**:
The web engine the browser gets from outside this project to show websites: WebView2 on Windows, WebKitGTK on Linux.
_Avoid_: Main engine, Edge, the engine (alone)

**Script engine**:
The part of the **own engine** that reads and runs JavaScript. It knows nothing about pages; the rest of the own engine gives scripts access to the page.
_Avoid_: JavaScript runtime, VM, interpreter (for the whole), the engine (alone)

**Page process**:
The separate, locked-down program in which the own engine runs. Each one serves a single site in a single tab.
_Avoid_: Renderer, content process, worker, sandbox (for the program)

**Site**:
For the own engine, one exact web address origin: `https`, the full host name and the port. `en.wikipedia.org` and `de.wikipedia.org` are two sites. On the reading list, the form list and the script list, "site" has its everyday meaning.
_Avoid_: Domain, registrable domain, website (for this boundary)

**Related hosts**:
Hosts that belong to one owner's domain by the public suffix list, such as `login.example.com` and `www.example.com`. They may share cookies but are still separate **sites**, each with page processes of its own.
_Avoid_: Same site, subdomains, registrable domain

**Network process**:
The separate, locked-down program that fetches real websites for the own engine. Each running browser profile has at most one, shared by all its own-engine tabs; it never shows or interprets a page.
_Avoid_: Network service, socket process, downloader, proxy

**Stopped page**:
What the browser itself shows in an own-engine tab whose page process ended or could not start, with one sentence saying why. Nothing on it comes from the page.
_Avoid_: Crash page, error page, sad tab

**Refusal page**:
What the browser itself shows in an own-engine tab in place of an address it did not open, because its rules forbid it or the site could not be reached, or in place of typed words that are no address. It says why, and nothing on it comes from the site.
_Avoid_: Error page, blocked page, stopped page (a page that had a page process and lost it)

**Test page**:
A page this project writes and ships with the browser for the own engine to open before it opens real sites. Tests written by others, such as web-platform-tests, are public tests, not test pages.
_Avoid_: Demo page, sample page, fixture

**Saved page**:
A private copy of a page from a site on the reading list or the form list, with its style sheets and pictures, that tests open instead of the live site. It is always the page that a visitor who is not signed in sees. It guards against steps backwards and never shows that a site works.
_Avoid_: Snapshot, recording, fixture, test page (a page this project writes)

**Imitated site**:
A small site this project writes for its own test server that signs people in and answers forms the way a site on the form list does, without that site's text. It knows only what was noted about the real site, so it never shows that the real site works.
_Avoid_: Fake site, mock, saved page (a copy of the real page), test page (shipped with the browser)

**Must-pass list**:
The public tests the own engine must keep passing. A test joins once it passes and leaves only with a written reason.
_Avoid_: Allow list, expectations, baseline

**Script-free view**:
How the own engine shows a website whose scripts do not run, because the own engine has no JavaScript yet or because the person turned that site's scripts off. Any page may open, but one that depends on scripts may look broken or empty in it.
_Avoid_: Script-free site, reader mode, no-JS mode

**Page before**:
The page an own-engine tab still shows after another was opened in it, until that one has something to show. Stop returns to it if no text of the new one has arrived, or if that one still shows nothing 5 seconds later.
_Avoid_: Old page, previous page, last page

**Reading list**:
The real sites the own engine must show well in script-free view, each with its reading tasks. It is not the owner's list in "on par", whose sites need scripts and signing in.
_Avoid_: Site list, supported sites, allow list

**Reading task**:
Something a person does on a reading-list site only by reading and following links. A site works when every one of its reading tasks succeeds.
_Avoid_: Test case, scenario, user story

**Form list**:
The real sites on which forms, and on some of them signing in, must work in the own engine without scripts, each with its form tasks. It stands beside the reading list and does not replace it.
_Avoid_: Sign-in list, login list, supported sites

**Form task**:
Something a person does on a form-list site by filling in and sending a form, such as searching, signing in or changing a setting. A site works when every one of its form tasks succeeds.
_Avoid_: Test case, scenario, user story

**Script list**:
The real sites on which things that need scripts must work in the own engine, each with its script tasks. It stands beside the reading list and the form list, whose tasks must also succeed with scripts on.
_Avoid_: JavaScript list, app list, supported sites

**Script task**:
Something a person does on a script-list site that fails without scripts, such as sorting a table or seeing suggestions while typing. A site works when every one of its script tasks succeeds.
_Avoid_: Test case, scenario, user story

**Majority bar**:
What must be shown before the owner ends the hold on releases: the own engine works on at least 60 of the 100 sites of a **final draw**, and is stable. It is not the **release gate**, which decides whether a release may contain the own engine's switch, and far less than **on par**.
_Avoid_: Majority list, release gate, on par

**Practice draw**:
100 sites drawn at random from the most visited ones, which are known while the own engine is improved. How many of them work is for information only.
_Avoid_: Test set, sample, site list

**Final draw**:
100 sites drawn afresh, from the newest list of most visited sites, once the owner thinks the own engine is ready. It alone decides the **majority bar**, and becomes a **practice draw** if the bar is missed.
_Avoid_: Test set, sample, final list

**Memory budget**:
The memory a tab may use to show one of the sites on the reading list. Going over it fails our tests; it never closes a page.
_Avoid_: Memory limit, hard limit (the point where the browser ends the page)

**Memory estimate**:
The **own engine**'s own count of what a page takes. Near its limit the page gets no more, long before the **hard limit** would end it.
_Avoid_: Memory budget, hard limit, heap size

**Hard limit**:
The memory at which the browser ends a **page process** or the **network process**, whatever it shows. It is far above any **memory budget** and is reached only by a broken or hostile page.
_Avoid_: Memory budget, memory cap, ceiling

**Opening gate**:
What must be proven before any build, the owner's included, may open a real site in the **own engine**. It asks for safety only, and a flaw that breaks one of its promises shuts it again.
_Avoid_: First gate, launch gate, the gate (alone: elsewhere in these documents a gate is any required check)

**Form gate**:
What must be proven before any build, the owner's included, may give a real site cookies, anything a person types or chooses in a form, or a saved login in the **own engine**. It comes after the opening gate, asks for safety only, and is shut by a flaw that breaks one of its promises or whenever the opening gate is shut.
_Avoid_: Second opening gate, cookie gate, sign-in gate (a search needs it too), the gate (alone)

**Release gate**:
What must be proven before a public release may contain the switch that turns on the **own engine**. Each later milestone adds its own conditions to it.
_Avoid_: Second gate, release checklist (that covers the whole browser), release candidate

**On par**:
The state in which the own engine may become the default, with the system engine still available for sites people choose. The sites on the owner's list work, speed and memory match the system engine on them, it runs in a sandbox, the browser's own features work with it, and the owner approves after a trial.
_Avoid_: Parity, finished, compatible
