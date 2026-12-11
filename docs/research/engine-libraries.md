# Libraries for fonts, images and text rules

Research for issue #102 (map: #100). Facts were read on 2026-12-11 from the published crates, their repositories, RustSec, and the manifests of Chromium, Firefox and Servo. This file recommends; it does not decide, and no dependency was added.

## Short answer

| Job | Recommendation | Runner-up | Why |
| --- | --- | --- | --- |
| Find installed fonts (in the browser process, not the page process) | `fontique` 0.14.0 | `fontdb` 0.24.0 | Asks Windows and Linux for fonts and fallback; `fontdb` scans folders and has no fallback |
| Read fonts and get glyph outlines | `skrifa` 0.50.0 | FreeType (C) through `freetype-sys` 0.23.0 | Takes bytes, forbids `unsafe`, is Chrome's font code on Linux and Android |
| Shape text | `harfrust` 0.16.2 | HarfBuzz (C++) through `harfbuzz_rs` 3.0.1 | Forbids `unsafe`, made by the HarfBuzz project, Servo's default |
| Turn outlines into pixels | `ab_glyph_rasterizer` 0.1.10 | `zeno` 0.3.3 | About 300 lines, no dependencies, only fills shapes. Our own drawing code may replace it |
| PNG | `png` 0.18.1 | `zune-png` 0.5.2 | Forbids `unsafe`; Chrome's PNG decoder |
| JPEG | `zune-jpeg`, default features off; prefer 0.5.16 once stable (0.5.15 today) | `jpeg-decoder` 0.3.2 | Without its SIMD features it forbids `unsafe` |
| WebP | `image-webp` 0.2.5 | libwebp (C) through `libwebp-sys` 0.14.5 | Forbids `unsafe`, but has open bugs (below) |
| GIF | `gif` 0.14.2 | Wuffs (C); no maintained Rust crate found | Forbids `unsafe` |
| Line breaks and grapheme boundaries | `icu_segmenter` 2.4.0 | `unicode-linebreak` 0.1.5 with `unicode-segmentation` 1.14.0 | Has the CSS `line-break` and `word-break` options |
| Text direction | `unicode-bidi` 0.3.18 | None found | Used by Servo; can take its Unicode data from ICU4X |
| Text encodings | `encoding_rs` 0.8.44 | None maintained; plain UTF-8 needs only the standard library | Implements the web's Encoding Standard; used by Firefox |

Four things to know before accepting the table:

1. **Every recommended crate for the page process works from bytes and compiles no C code.** None of them opens files, so they fit a process with no file access. Only `fontique` needs the system, and it belongs in the browser process.
2. **"No `unsafe`" does not mean "cannot crash".** The current PNG and JPEG releases have known panics on broken files, and WebP has open reports of them. A panic must mean "broken image", not a lost page, and sizes must be limited before decoding.
3. **Milestone 1 can start with less.** Its pages ship with the browser, so it could ship its own test fonts, use UTF-8 only, and leave out `fontique`, `encoding_rs` and the image formats it does not show.
4. **`rustybuzz` and `ttf-parser` are out.** RustSec marks both as unmaintained and points to `harfrust` and `skrifa` ([RUSTSEC-2026-0206](https://rustsec.org/advisories/RUSTSEC-2026-0206.html), [RUSTSEC-2026-0192](https://rustsec.org/advisories/RUSTSEC-2026-0192.html)).

## How this was checked

- **Versions, dates, licences, sizes:** the crates.io API, for example [skrifa](https://crates.io/api/v1/crates/skrifa). The same address with another crate name gives the others. "Size" is the compressed download, not what it adds to our program.
- **`unsafe`:** a script removed comments, strings, test modules and test folders from the published source, then counted the word `unsafe`. It includes code for processors and systems we do not use, so it is an upper bound and a rough guide, not an audit.
- **C code:** lines in `.c`, `.cc`, `.cpp`, `.h`, `.hh`, `.hpp`, `.S` and `.asm` files in the published crate, comments included.
- **File access:** a search for `std::fs`, `std::net`, `std::process`, `std::env` and `File::open` in the same stripped source of the page-process set and everything it pulls in. The only hits were in tests and a build script.
- **Dependencies:** `cargo tree` for Windows and Linux. Nothing was built or run, so there are **no measurements of speed, memory or program size** here.
- **Advisories:** the RustSec database at commit [9af89d8](https://github.com/rustsec/advisory-db/tree/9af89d8dc6de67777f9d58b78106c8add835ea2b).

Manifests were read at fixed commits: [Chromium d0d534d](https://github.com/chromium/chromium/tree/d0d534d826301f60abecfbf13d33cf7305dfac89), [Firefox 98c13f2](https://github.com/mozilla-firefox/firefox/tree/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68), [Servo 5860b0c](https://github.com/servo/servo/tree/5860b0cabaa61671a05fa2b89627381b2ef2c9f9).

### The page-process set as a whole

The ten recommended page-process crates plus `icu_properties` resolve to 54 crates in the running program on Windows, and 11 more used only while compiling. None has C code. 23 of the 54 have no `unsafe` at all; the rest hold about 1,480 uses, mostly in small base crates (`bytemuck`, `zerovec`, `encoding_rs`, `simdutf8`, `yoke`). So our own code can stay free of `unsafe`, but the process is not.

All licences allow use in an MIT project: MIT, Apache-2.0, Zlib, BSD-3-Clause, Unicode-3.0 and similar. `ab_glyph_rasterizer` is Apache-2.0 only and ICU4X is Unicode-3.0 only, so their notices must ship with the browser.

No crate in the set has an open RustSec advisory at these versions. `smallvec`, `once_cell`, `zerovec` and `zerovec-derive` have old ones that are fixed.

## Finding fonts

This runs in the browser process. It picks a font and hands its bytes to the page process.

| | `fontique` 0.14.0 | `fontdb` 0.24.0 |
| --- | --- | --- |
| Released | 2026-12-02 (8 releases in a year) | 2026-07-29 (1 release in a year) |
| Licence, size | Apache-2.0 or MIT, 64 kB | MIT, 119 kB |
| `unsafe` | 66, almost all calls into the system's font service | 3, for memory-mapped files |
| C code | None included; on Linux it uses the system's fontconfig library | None |
| Used by | Parley, egui | cosmic-text, Typst |

- `fontique` describes itself as "font enumeration and fallback" ([README](https://docs.rs/crate/fontique/0.14.0/source/README.md)). On Windows it asks DirectWrite, including its fallback service ([source](https://docs.rs/crate/fontique/0.14.0/source/src/backend/dwrite.rs)). System fonts can be switched off, and fonts can be registered from memory ([source](https://docs.rs/crate/fontique/0.14.0/source/src/collection/mod.rs)).
- `fontdb` scans known folders, "does not interact with the system API" and lists fallback as a non-goal ([README](https://docs.rs/crate/fontdb/0.24.0/source/README.md)).
- **Known problem:** on Windows, `fontique` returned a font without the character for some Chinese text ([issue 644](https://github.com/linebender/parley/issues/644), open since June 2026). The browser process must check that the chosen font has the character, and try the next.
- Fontique's fontconfig use needs a development package to build on Linux unless its `fontconfig-dlopen` feature is on. The browser already depends on the `windows` crate at the version `fontique` uses (0.62).
- `font-kit` 0.14.3 was not chosen: last release May 2025, and on Linux it brings FreeType.

Users: [egui](https://github.com/emilk/egui/blob/8eb1d277db1811d96594f6dad394df57683c1e04/Cargo.toml), [cosmic-text](https://github.com/pop-os/cosmic-text/blob/b07cb90a872cb9fec7fea1c72d734f81907fe3ad/Cargo.toml), [Typst](https://github.com/typst/typst/blob/1af45c6794f447ea298468aaf4fe651997987d3d/Cargo.toml).

## Reading fonts and glyph outlines: `skrifa`

- **Release:** 0.50.0, 2026-11-10. MIT or Apache-2.0. 350 kB, plus 938 kB for its parser `read-fonts`.
- **`unsafe`:** none; `skrifa` and `read-fonts` both forbid it ([skrifa](https://docs.rs/crate/skrifa/0.50.0/source/src/lib.rs), [read-fonts](https://docs.rs/crate/read-fonts/0.47.0/source/src/lib.rs)). Their helper `font-types` has 4 uses, and turning bytes into numbers is left to `bytemuck`.
- **Bytes:** a font loads "from owned or shared bytes" ([README](https://docs.rs/crate/skrifa/0.50.0/source/README.md)).
- **What it gives:** character map, metrics, variable fonts, hinting, outlines, and colour and bitmap glyph data. It does not paint: we receive lines and curves.
- **Used by:** Chrome uses it for system fonts on Linux and Android since version 136, and removed FreeType from Blink in version 145. On Windows and Mac, Google describes it for web fonts the system cannot show ([Chrome blog](https://developer.chrome.com/blog/memory-safety-fonts)). Servo lists 0.49. Firefox includes it, but by default only in Nightly builds ([configure](https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/toolkit/moz.configure)) and with its setting off ([settings](https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/modules/libpref/init/StaticPrefList.yaml)).
- **Costs:** 16 releases in a year, often with breaking changes. `skrifa` and `harfrust` must use the same `read-fonts` version or the program carries two. egui is held back for this reason ([its note](https://github.com/emilk/egui/blob/8eb1d277db1811d96594f6dad394df57683c1e04/Cargo.toml)). Upgrade the two together.
- **Panics** are a known open topic upstream ([issue 1701](https://github.com/googlefonts/fontations/issues/1701)).

**Runner-up, FreeType:** mature, but `freetype-sys` 0.23.0 carries about 334,000 lines of C (with headers and a bundled libpng). Google names FreeType's memory errors as the reason Chrome left it (same blog).

**Colour emoji cross into drawing.** `skrifa` walks a colour glyph and calls us for each layer, gradient and blend ([source](https://docs.rs/crate/skrifa/0.50.0/source/src/color/mod.rs)). Painting those is our drawing code.

## Shaping: `harfrust`

Shaping turns characters into positioned glyphs (ligatures, Arabic joining, kerning).

- **Release:** 0.16.2, 2026-11-27. MIT. 432 kB. 24 releases in a year.
- **`unsafe`:** none; it forbids it ([source](https://docs.rs/crate/harfrust/0.16.2/source/src/lib.rs)).
- **Correctness:** it matches HarfBuzz 15.2.0 ([README](https://docs.rs/crate/harfrust/0.16.2/source/README.md)). Run against HarfBuzz's own main shaping suite it passes 5,012 of 5,021 tests; the nine failures are Arabic fallback for fonts without the needed tables ([HARFBUZZ.md](https://github.com/harfbuzz/harfrust/blob/61fa4359c882/HARFBUZZ.md)). It has no Graphite font support.
- **Bytes:** it shapes the same `Font` value as `skrifa`.
- **Hostile fonts:** it limits the work and memory spent preparing a font's tables ([source](https://docs.rs/crate/harfrust/0.16.2/source/src/budget.rs)).
- **Used by:** Servo, as the default shaper ([features](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/servo/Cargo.toml), [code](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/fonts/shapers/mod.rs)). Chromium compiles it in ([build flag](https://github.com/chromium/chromium/blob/d0d534d826301f60abecfbf13d33cf7305dfac89/third_party/harfbuzz/harfbuzz.gni)), but `HarfRustShaping` has status `test`, so it is not on for ordinary users ([features file](https://github.com/chromium/chromium/blob/d0d534d826301f60abecfbf13d33cf7305dfac89/third_party/blink/renderer/platform/runtime_enabled_features.json5)).

**Runner-up, HarfBuzz itself:** the reference, but about 209,000 lines of C++ in `harfbuzz_rs` 3.0.1 (HarfBuzz 14.6.0), with 819 uses of `unsafe` in the Rust wrapper, most of them generated. `harfbuzz-sys` 0.8.0 bundles the much older HarfBuzz 8.4.0 and has no safe interface.

`swash` 0.2.10 also shapes and draws glyphs, with 54 uses of `unsafe`. It accepts `skrifa` only up to 0.44, so it would add a second copy of the font parser beside `harfrust`.

## Outlines to pixels: `ab_glyph_rasterizer`

This job is small: fill a shape made of lines and curves and return how much of each pixel it covers.

| | `ab_glyph_rasterizer` 0.1.10 | `zeno` 0.3.3 |
| --- | --- | --- |
| Released | 2025-08-12 | 2025-05-08 |
| Licence, size | Apache-2.0, 11 kB | Apache-2.0 or MIT, 46 kB |
| Code | about 300 lines, no dependencies | about 5,000 lines, no dependencies |
| `unsafe` | 5, only to choose a faster version of the same safe code | 1, an unchecked number conversion |
| Extra features | None | Colour-fringe (subpixel) masks, strokes, dashes, fill rules |

- **Why the smaller one:** it does only this job, and its pixel writes are checked ([source](https://docs.rs/crate/ab_glyph_rasterizer/0.1.10/source/src/raster.rs)).
- **Why not `zeno`:** it converts coordinates with `to_int_unchecked` ([source](https://docs.rs/crate/zeno/0.3.3/source/src/raster.rs)). Rust defines that as undefined behaviour for values that do not fit, and the function has no check. We did not find or try an input that reaches this from a real font. Its strokes and dashes are also general drawing, which is our job.
- **A rule for either:** check the outline's bounds first and refuse huge or non-finite values. In `ab_glyph_rasterizer`, a line far outside the box can loop for a very long time, because out-of-range pixels are skipped one by one (our reading of the source, not tested).
- **Weakest evidence in this file:** we found no browser using either one directly. `zeno` is used by `swash`; `ab_glyph_rasterizer` by `ab_glyph`.
- **Out of bounds:** `vello_cpu`, `glifo` and `tiny-skia` are general 2D drawing.

**This may not need a library.** Our drawing code must fill shapes anyway, for example rounded corners. If it can fill any path, glyph outlines can go through the same code and this dependency disappears.

## Images

All four decoders read from memory. We suggest using them directly. The `image` crate wraps the same four and adds formats we do not need.

| | `png` | `zune-jpeg` | `image-webp` | `gif` |
| --- | --- | --- | --- | --- |
| Version, date | 0.18.1, 2026-02-14 | 0.5.15, 2026-03-26 | 0.2.5, 2026-12-02 | 0.14.2, 2026-04-09 |
| Licence | MIT or Apache-2.0 | MIT, Apache-2.0 or Zlib | MIT or Apache-2.0 | MIT or Apache-2.0 |
| Size | 125 kB | 88 kB | 82 kB | 38 kB |
| `unsafe` | Forbidden | 71, all off without the `x86` and `neon` features | Forbidden | Forbidden |
| Other crates pulled in | 9 | 1 | 2 | 2 |
| Built-in limit | 64 MiB of allocations | Maximum width and height | Memory limit, unlimited by default | 50 MB a frame |

Source for limits: [png](https://docs.rs/crate/png/0.18.1/source/src/decoder/mod.rs), [zune-core](https://docs.rs/crate/zune-core/0.5.4/source/src/options/decoder.rs), [image-webp](https://docs.rs/crate/image-webp/0.2.5/source/src/decoder.rs), [gif](https://docs.rs/crate/gif/0.14.2/source/src/reader/mod.rs).

**PNG.** Chromium builds Skia with `SK_CODEC_DECODES_PNG_WITH_RUST`, which uses this crate ([skia/BUILD.gn](https://github.com/chromium/chromium/blob/d0d534d826301f60abecfbf13d33cf7305dfac89/skia/BUILD.gn)). Its own code has no `unsafe`; its checksum helpers `crc32fast` and `simd-adler32` do. Release 0.18.1 still panics on a broken palette; the fix is merged but not released ([issue 721](https://github.com/image-rs/image-png/issues/721)). Compressed text inside a PNG has no size limit when read, so do not read it ([issue 696](https://github.com/image-rs/image-png/issues/696)).

**JPEG.** With default features off, the compiler forbids `unsafe` in the crate; its documentation says this makes decoding slower ([source](https://docs.rs/crate/zune-jpeg/0.5.15/source/src/lib.rs)). Security comes before speed in this project, so start there and measure. Fuzzing found panics in 0.5.15 that are gone in 0.5.16-rc2 ([issue 409](https://github.com/etemesi254/zune-image/issues/409)), so prefer 0.5.16 when it is stable. Servo uses it through `image`. Chromium includes 0.5.16-rc2, but its switch is off by default ([source](https://github.com/chromium/chromium/blob/d0d534d826301f60abecfbf13d33cf7305dfac89/skia/rusty_jpeg_feature.cc)). `jpeg-decoder` says it is in maintenance mode and points to `zune-jpeg` ([README](https://docs.rs/crate/jpeg-decoder/0.3.2/source/README.md)).

**WebP is the weakest image choice.** These bugs are still in the 0.2.5 source, released 2026-12-02:

- Some lossless files decode to different pixels than libwebp gives ([issue 209](https://github.com/image-rs/image-webp/issues/209)).
- Small files can cause large allocations ([issue 194](https://github.com/image-rs/image-webp/issues/194), [issue 197](https://github.com/image-rs/image-webp/issues/197)).

Two reported panics in animated files are also open ([issue 215](https://github.com/image-rs/image-webp/issues/215), [issue 182](https://github.com/image-rs/image-webp/issues/182)); they were reported against earlier versions, and we did not re-test them.

The other choice is libwebp: correct and fast, but about 73,000 lines of C. Its 2023 memory bug was used in real attacks ([RUSTSEC-2023-0061](https://rustsec.org/advisories/RUSTSEC-2023-0061.html)). Chromium still uses it ([BUILD.gn](https://github.com/chromium/chromium/blob/d0d534d826301f60abecfbf13d33cf7305dfac89/third_party/blink/renderer/platform/image-decoders/BUILD.gn)). With security first, we accept the Rust crate's bugs. Milestone 1 does not need WebP unless a test page shows one.

**GIF.** Servo uses `gif` through `image`. The crate returns frames; combining them (disposal and transparency) is our code. `gif-dispose` 6.0.0 exists for that and has no `unsafe` of its own. Chromium links Wuffs, which is C ([skia/BUILD.gn](https://github.com/chromium/chromium/blob/d0d534d826301f60abecfbf13d33cf7305dfac89/skia/BUILD.gn)); the `wuffs` crate on crates.io dates from 2021.

## Unicode text rules

### Line breaks and graphemes: `icu_segmenter`

- **Release:** 2.4.0, 2026-10-22. Licence Unicode-3.0. From ICU4X, the Unicode organisation's Rust library.
- **`unsafe`:** 2 uses in the crate; more in its shared base crates (`zerovec` 229, `yoke` 90).
- **No file access:** its data is compiled in. The source data is large (over 8 MB of text for dictionaries), so what ends up in the program should be measured. Firefox ships its own trimmed data crate ([Firefox notes](https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/intl/docs/icu4x.md)). A constructor without Thai, Lao, Khmer and Burmese support also exists ([source](https://docs.rs/crate/icu_segmenter/2.4.0/source/src/line.rs)).
- **CSS:** it takes `line-break`, `word-break` and the content language as options (same source).
- **Old rules:** its stable line breaker follows Unicode 15.1; the version 17 one needs the `unstable` feature (same source).
- **Already half here:** the browser's lock file has ICU4X 2.4.0 base crates through `url`.
- **Used by:** Firefox (above) and Servo, for line breaking in layout ([source](https://github.com/servo/servo/blob/5860b0cabaa61671a05fa2b89627381b2ef2c9f9/components/layout/flow/inline/line_breaker.rs)).

**Runner-up:** two small crates with no dependencies and no `unsafe`. `unicode-segmentation` is current (2026-12-08, Unicode 18). `unicode-linebreak` is not: last release 2023, Unicode 15.0, and no CSS options ([source](https://docs.rs/crate/unicode-linebreak/0.1.5/source/src/lib.rs)).

### Text direction: `unicode-bidi`

- **Release:** 0.3.18, 2024-12-16. MIT or Apache-2.0. 58 kB, no dependencies, 1 use of `unsafe`.
- **Used by:** Servo's layout. Firefox lists it too ([manifest](https://github.com/mozilla-firefox/firefox/blob/98c13f22ed4f055a0e2ab9b80bc7debc1a2d9d68/toolkit/library/rust/shared/Cargo.toml)).
- **Data:** its own tables are Unicode 16. `icu_properties` has a `unicode_bidi` feature that supplies Unicode 18 data instead ([source](https://docs.rs/crate/icu_properties/2.4.0/source/src/bidi.rs)).
- **Known bug:** a rule for more than 63 nested brackets is fixed in the repository but not released ([pull request 155](https://github.com/servo/unicode-bidi/pull/155)). It gives the wrong order, not a crash.

Shaping also needs each character's script, to split text into runs. `icu_properties` has it, so no further crate is needed.

## Text encodings: `encoding_rs`

- **Release:** 0.8.44, 2026-10-30. (Apache-2.0 or MIT) and BSD-3-Clause. 554 kB, mostly tables.
- **`unsafe`:** 166 uses, mainly for speed. This is the highest count among the crates we would use directly.
- **Scope:** it implements the Encoding Standard, the list of encodings the web uses, and has been in Firefox since version 56 ([README](https://docs.rs/crate/encoding_rs/0.8.44/source/README.md)). Servo uses it too.
- **No real alternative:** the older `encoding` crate is unmaintained ([RUSTSEC-2021-0153](https://rustsec.org/advisories/RUSTSEC-2021-0153.html)).
- **Timing:** milestone 1 pages are ours and can be UTF-8, which the standard library decodes. Add this crate when real pages arrive. `chardetng` 1.0.0, by the same author, guesses the encoding of pages that do not say; it is also for later.

## Where fonts end and layout begins

| Step | Who does it |
| --- | --- |
| Font bytes to character map, metrics, outlines | `skrifa` |
| One run of text (same font, script, direction) to positioned glyphs | `harfrust` |
| Where a line **may** break; direction level of each character | `icu_segmenter`, `unicode-bidi` |
| Splitting text into runs; choosing a font per character | Our code |
| Where a line **does** break; line height, alignment, boxes | Our code |

Over the line, so not candidates: `parley` ("rich text layout", [README](https://docs.rs/crate/parley/0.14.0/source/README.md)) and `cosmic-text`.

Unclear, left as a question: `parley_engine` 0.14.0 calls itself "low level text layout". It splits a paragraph into runs, shapes it, and reshapes the ends of lines, but the caller picks the line breaks ([README](https://github.com/linebender/parley/blob/5a15ec0e70c9bf94a2c515877554f06dd625d80a/parley_engine/README.md)). It would save real work. It also sits closer to layout than anything in the table.

## Needed later, not now

- **Web fonts (WOFF2):** `wuff` 0.2.10 unpacks them in Rust without `unsafe` of its own. Servo enables it through `fontsan`. Chrome also passes fonts through a sanitiser first (Chrome blog above).
- **Colour profiles in images:** `moxcms` is in Chromium's and Servo's lock files. Without one, some photos show slightly wrong colours.
- **Web addresses:** the browser already has `url` 2.5.9, the version that fixes [RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592.html).

## Not verified

- Speed, memory use and added program size of any crate. Nothing was built.
- How text from `skrifa` and either rasteriser looks beside normal Windows text. `ab_glyph_rasterizer` gives grey smoothing only.
- Whether `unicode-bidi` is active in release Firefox; only its manifest was read.
- Whether the panics reported against earlier WebP and JPEG versions all still happen. Issue reports were read, not reproduced.
- The `unsafe` inside these crates was counted, not reviewed.

## Questions for the map

1. Do glyphs go through our own path-filling code, or through a small library first?
2. How does the page process ask for a font it lacks, and are font bytes copied or shared? Copying costs memory for large fonts; sharing memory needs `unsafe` somewhere outside the engine.
3. Does milestone 1 use installed fonts, or only fonts that ship with the test pages? Shipped fonts make tests give the same result on every computer.
4. Is `parley_engine` allowed, or is splitting text into runs our job?
5. Are images decoded in the page process or in a separate, even more restricted one? And does a decoder panic end only that image?
6. Is grey text smoothing enough on Windows, or must it match ClearType?
