# Records of libraries

What we know about a library that the own engine or its programs added, written when it
was added. A record is a reason to trust, not a claim that every line was read.

## `url` 2.5.9, for web addresses

Added on 2026-12-21 to the page program through `web-address/` (issue #205). The browser
already used the same release for its own addresses.

**What it does here.** It reads and resolves every address on a page and in its style
sheets, and gives the host and port that decide which site an address belongs to. All of
this is text written by strangers.

**Who makes it.** The Servo project (<https://github.com/servo/rust-url>). On crates.io
its team and three people can publish it. `idna_adapter` is by Henri Sivonen (Mozilla),
and the `icu_` libraries by the Unicode Consortium's ICU4X project
(<https://github.com/unicode-org/icu4x>).

**Why we trust it.** It is the usual address reader for Rust: about 350 million downloads
in the last 90 days, and `wry`, which the browser is built on, uses it too. It is tested
with the public URL tests, which we also run ourselves
(`web-address/tests/wpt-url/README.md` lists the 52 of 987 that fail), and it is fuzzed
every night (`engine/fuzz/README.md`).

**What comes with it.** These libraries are new in the page program. The others it needs
(`smallvec`, `utf8_iter`, `zerovec` and more ICU4X basics) were there already for line
breaking.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `url` | 2.5.9 | Reading and resolving | 1 |
| `percent-encoding` | 2.3.2 | `%20` and the like | 4 |
| `form_urlencoded` | 1.2.3 | Forms; needed by `url`, not used by us | 2 |
| `idna` | 1.1.0 | International names | 16 |
| `idna_adapter` | 1.2.2 | Connects `idna` to ICU4X | 0 |
| `icu_normalizer` | 2.4.0 | One way of writing each letter | 35 |
| `icu_normalizer_data` | 2.4.0 | Its tables | 18, generated |
| `icu_properties` | 2.4.0 | What kind a letter is | 0 |
| `icu_properties_data` | 2.4.0 | Its tables | 255, generated |

**`unsafe` and C.** No C code. The `unsafe` blocks were counted by searching the sources
for the word outside comments. Those in the first four libraries turn bytes that were just
checked or made into text without checking them again. Those in `icu_normalizer` do the
same for letters, and walk through a piece of text by pointer. The table libraries are
written by ICU4X's own tool, and their blocks say that a table built into the program has
the right form.

**Past flaws**, from the RustSec database on 2026-12-21:

- [RUSTSEC-2024-0421](https://rustsec.org/advisories/RUSTSEC-2024-0421.html) in `idna`
  before 1.0.0: two different names could count as one, such as `example.org` and
  `xn--example-.org`. This is the kind of flaw that matters most here, because it could
  make two sites one.
- [RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592.html) in `url`
  before 2.5.9: asking for the origin of a deeply nested `blob:` address overflowed the
  stack. We do not call that function.

No published flaw is known for the versions used. Our fuzzing found two that are not in
that database, both for `file:` addresses with a part that looks like a Windows drive:
debug builds of 2.5.9 panic on some relative addresses there, and some addresses read
differently when read a second time. The engine never resolves against `file:` addresses,
and none ever opens. The other libraries in the table have no entry.

**Limits we add.** `web-address/` refuses an address over 8,192 bytes before the library
sees it, and contains no `unsafe` itself.
