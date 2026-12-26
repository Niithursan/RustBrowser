# Saved pages

Real sites are tested from saved pages, never from the live web (decision record
`docs/adr/0013-real-sites-are-tested-from-private-saved-pages.md`). The pages belong to
their sites, so they are in the private repository `RustBrowser-saved-pages`. This folder
has only `pages.txt`: for each page a name, the views it is recorded in, the day it was
saved, a checksum and its address.

The program in `engine/saved-pages/` saves the pages and records beside each what the
system engine (WebView2) shows for it with scripts off. Saving and recording work on
Windows only; reading and checking work everywhere. Nothing in CI saves a page or visits a
site. CI tests the program with a page of our own.

## Using it

```powershell
# Once: the pages, as a clone of the private repository.
git clone -c core.autocrlf=false https://github.com/Niithursan/RustBrowser-saved-pages target/saved-pages

# Compare every page with its checksum in the list.
cargo run --release -p own-engine-saved-pages -- check

# Save the pages that are in the list but not there yet, and record them.
cargo run --release -p own-engine-saved-pages -- save
cargo run --release -p own-engine-saved-pages -- by-hand

# Record all pages again and compare: nothing may differ. Changes nothing.
cargo run --release -p own-engine-saved-pages -- compare

# Memory and times. Use the computer for nothing else meanwhile.
cargo run --release -p own-engine-saved-pages -- measure
```

Every command also takes names from the list. Windows open on the second screen, if there
is one, and stay in front. Afterwards commit the changed folders in `target/saved-pages`
and `pages.txt` here.

## How pages are saved

- WebView2 opens the page with scripts off, in each of the page's views. It has no network:
  the program answers all its requests, and fetches a file when it is asked for one that it
  does not have yet. So a page is saved with exactly what the system engine needs for it.
- One request at a time, with at least 2 seconds between two to the same server, or as long
  as its `robots.txt` asks (30 seconds for Hacker News). What `robots.txt` does not allow
  programs is left out and named in the page's `page.json`; so is what stays busy.
- A file that several pages saved on the same day share is fetched once.
- Files are written byte for byte as they came, still packed with gzip if they were. Of the
  headers only those that matter for showing a page are kept, and no cookies: some sites
  send each visitor's own network address back.
- The program never asks Project Gutenberg or lite.cnn.com for anything: the first is for
  people only, and the `robots.txt` of the second allows programs nothing. `by-hand` opens
  a window with a list of their pages. A person opens each one, and
  WebView2 loads it as any browser does; the program keeps what arrived, which WebView2
  hands over unpacked. The list comes back when a page is kept.

## What lies in a page's folder

| File | What it is |
| --- | --- |
| `page.json` | The address, the day, and each file with its own address, status and headers |
| `files/` | The files |
| `system-engine/1920x1080-100.json` | The layout at 1920x1080, scale 1 and 100% zoom |
| `system-engine/960x1080-100.json` | The same in a window half as wide, for one page of each site |
| `system-engine/1920x1080-150.json` | The same at 150% zoom, for one page of each site |
| `system-engine/measures.json` | Memory and times |

`engine/saved-pages/src/recording.rs` says what each number means. In short:

- **Layout:** every word in the order of the page's HTML with its place in CSS pixels,
  whether a person can see it (or why not: invisible, cut off, covered, beside the page, or
  without a place, as in a closed `<details>`), how well it stands out from what is behind
  it, its link and its size. Every picture with its place, its own size and whether it is
  missing. The page is as if every file had arrived.
- **Not in it:** text that the engine makes itself, such as list bullets and `content`, and
  the text of form controls.
- **Memory:** what the page adds to the private memory of all of WebView2's processes, once
  it no longer changes, at 100% and at 150% zoom, in the middle of three runs, each with a
  new WebView2. Measured as in issue #181 but with a page area of 1920x1080. The most it
  added while it opened and was scrolled from start to end is beside it.
- **Times:** from handing over the page, or from the new size or zoom, until the picture
  that shows it was ready, read from WebView2's own trace. Opening is the middle of five
  runs with every file in memory; resizing and zooming are 100 steps each, the same as the
  own engine's in `engine/tests/measure.rs`.

The checksum is SHA-256 over one line for each file of the folder, sorted by name: the
file's SHA-256, two spaces, its name with `/`, and a line feed. It covers the recordings.

## Replacing a page

Only on purpose (issue #190): a redesign that affects a reading task, or a page that is
gone. Saving a page removes its old recordings, so record and measure it in the same
change, with the reason, and never together with a change of the engine.
