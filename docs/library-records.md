# Records of libraries

What we know about the libraries in the own engine's programs, the page program and the
network program, and about what only builds them. A record is a reason to trust, not a claim
that every line was read. The browser's other libraries have none.

`cargo vet` checks in CI (`security.yml`) that each of these libraries, in exactly the
version we use, has either a review that somebody else published or a record here. Its files
are in `supply-chain/`:

- `config.toml` names the nine published lists we use, among them Mozilla's and Google's.
  What they call safe to deploy counts as `known`. `cargo vet explain-audit NAME VERSION known`
  says who reviewed a library. The programs have to be `known` throughout. For everything
  else, such as the browser's window and web view libraries, tests and the layout test
  runner, `listed` is enough: a new version fails until somebody lists it, but nobody
  reviewed it.
- `audits.toml` has our records. `.github/scripts/library_records.py` checks that each has a
  row in a table below, with its version, in a section with all four parts: who makes it, why
  we trust it, its `unsafe` and C, and its past flaws.
- The exemptions with `known` in `config.toml` are libraries that Cargo's lock file connects
  with the programs, though they are in neither, on Windows or Linux, and do not build them
  either. The same script checks that. It needs Python 3.11 or later, and CI runs it on both
  systems, because what builds a program depends on the computer that builds it.

A library from anywhere but crates.io, such as a Git address or a copy in this repository, is
refused: `cargo vet` would take it for our own code.

**When the check fails** after a library was added or raised, first run `cargo vet` without
`--locked`: a new review may have been published. Otherwise:

1. For the programs, add or change the record here, then
   `cargo vet certify NAME VERSION --criteria known --who "Rust Browser" --notes "docs/library-records.md"`,
   and take the entry of the version before out of `audits.toml`.
2. For anything else, `cargo vet add-exemption NAME VERSION --criteria listed`, and
   `cargo vet prune` for the versions no longer used.

The fuzzing package (`engine/fuzz/`) has a lock file of its own and is not checked: it never
leaves the computer that runs it.

Counts of `unsafe` blocks are ours, made by searching, and differ by a few with how one counts.

## `url` 2.5.9, for web addresses

Added on 2026-12-21 to the page program through `web-address/` (issue #205). The browser
already used the same release for its own addresses.

**What it does here.** It reads and resolves every address on a page and in its style
sheets, and gives the host and port that decide which site an address belongs to. All of
this is text written by strangers. Since 2026-12-26 the engine also uses `icu_normalizer`
directly, to take the accents off a page's text when the person looks for words in it
(issue #232).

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

## `ureq` 3.6.0, for HTTP

Added on 2026-12-22 to the library that fetches, `fetching/` (issue #209, decision record
0009). Nothing people get uses that library yet.

**What it does here.** It sends the request the browser wrote and reads the answer as
HTTP/1.1: the first line, the headers and where the contents end. All of an answer is
written by strangers. It decides nothing: following redirects, using a proxy, unpacking,
and headers of its own are turned off or left out, and it neither looks names up nor
brings TLS. We give it the addresses and the encrypted connection.

**Who makes it.** Martin Algesten and others (<https://github.com/algesten/ureq>).
`httparse` and `http` are by the makers of `hyper` (<https://github.com/hyperium>).

**Why we trust it.** It and `ureq-proto`, where the protocol is, forbid `unsafe`. It is
small enough to read: the parts named here were read for this record. How we use it is
tested against a server of our own (`fetching/tests/local_server.rs`), which also checks
that nothing is added to a request, and what it makes of answers is fuzzed every night
(`engine/fuzz/README.md`).

**What comes with it.**

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `ureq` | 3.6.0 | Requests and connections | 0, forbidden |
| `ureq-proto` | 0.7.2 | HTTP/1.1, step by step | 0, forbidden |
| `httparse` | 1.10.1 | The first line and the headers | 50 |
| `http` | 1.5.0 | Types for requests and answers | 51 |
| `bytes` | 1.12.1 | Shared pieces of memory | 62 |
| `itoa` | 1.0.18 | Numbers as text | 12 |
| `base64` | 0.23.1 | Passwords for proxies; not used by us | 10 |
| `utf8-zero` | 0.8.1 | Text that arrives in pieces; not used by us | 3 |
| `log` | 0.4.35 | Messages for developers, which nobody listens to | 3 |

`http`, `bytes`, `itoa`, `base64` and `log` were in the project already.

**`unsafe` and C.** No C code. The blocks were counted by searching the sources, without
their tests, for the word outside comments. Those in `httparse` read bytes by pointer,
several at a time; it is the only library here that reads a server's bytes with `unsafe`.

**Past flaws**, from the RustSec database on 2026-12-21: none in `ureq`, `ureq-proto`,
`httparse`, `itoa`, `utf8-zero` or `log`. `http` had two before 0.1.20
([RUSTSEC-2019-0033](https://rustsec.org/advisories/RUSTSEC-2019-0033.html),
[-0034](https://rustsec.org/advisories/RUSTSEC-2019-0034.html)), `bytes` one before 1.11.1
([RUSTSEC-2026-0007](https://rustsec.org/advisories/RUSTSEC-2026-0007.html)) and `base64`
one before 0.5.2 ([RUSTSEC-2017-0004](https://rustsec.org/advisories/RUSTSEC-2017-0004.html)).

**What to know when raising it.** The part through which we look names up and connect is
in its `unversioned` module and may change in any minor release, so exactly this release
is asked for. Look again at what is on by default: in this one it would take a proxy from
the environment and follow ten redirects. It is not strict about the sizes of chunks (it
takes `+5`), and contents that end in an error may lose what came with it: a broken chunk, or
a TLS record that cannot be decrypted, takes along the good contents that arrived with it. In
an answer of HTTP/1.0 it leaves the sizes of chunks in the contents, so we refuse such an
answer.

**Limits we add.** The start of an answer may have 64 KiB (`LongHeaders`). More than 128
headers are refused too, which is its own limit (`BadAnswer`). An answer has to start within
30 seconds (`NoAnswer`) and its contents may not be silent for 30 seconds (`FellSilent`). It
sets no limit on contents; the rules stop taking them (`request-rules/src/loader.rs`).

**What its limits on time leave out:**

- Our name lookup. `ureq` hands the time that is left to whoever looks names up, and ours
  asks the system, which knows no limit.
- The certificate check, after which a time that ran out meanwhile is a problem with the
  certificate and not `NoAnswer`. It runs between two reads of the connection, and only those are
  timed. Four issuer addresses where nothing answered held a request for 15 seconds.
- The limit for connecting starts again for the encryption after it, so both together can
  take twice as long.
- Answers that only announce another one (1xx). Their number has no limit: 400,000 in a row
  were taken. As each is a sign of life, a limit on silence does not end this; it takes one
  for the whole start of an answer.

So a thread of its own asks, and `Fetcher::fetch` waits for it no longer than the limit. That
thread knows when its time is up (`in_time` in `fetching/src/connect.rs`) and then contacts
and sends nothing more, but a lookup or a certificate check still has to end by itself. Whoever
calls `fetch` is held up for up to 30 seconds, and so must not be the thread that answers
whether its process still responds; in the network process each request has its own.

**Connections it keeps.** Before it uses one again it looks whether the server has closed it.
Whether more arrived than the answer said it sees only in its own buffer. What waits in TLS or
below it would be taken for the next answer, so `Encrypted::is_open` in
`fetching/src/connect.rs` looks there and such a connection is not kept. It closes those unused
for too long only when the next request comes, so `fetching/src/kept.rs` closes them in time.

**Ending a request.** It has no way to, except for all requests of an agent at once
(`Agent::shutdown`, which a `Fetcher` calls when it goes). Each connection registers a handle
for that, and a request that is no longer wanted ends its own connection with it
(`fetching/src/cancel.rs`). The connections are ours (`fetching/src/tcp.rs`), not `ureq`'s: on
Windows, shutting its own down does not wake a thread that already waits for the server. One
page whose server stayed silent left 900 threads and 660 MB behind in that way, for up to 30
seconds; the same page now leaves none. We also go through a name's addresses ourselves, as
`ureq` would try the next one for a request that has ended.

## `rustls` 0.23.49 with `aws-lc-rs` 1.20.0, for encryption

Added on 2026-12-22 to `fetching/` (issue #209, decision record 0009).

**What it does here.** `rustls` speaks TLS 1.3 and 1.2 with servers and reads every
message they send. `aws-lc-rs` does its arithmetic: exchanging keys,
checking signatures, and encrypting. `rustls-platform-verifier` hands the server's
certificate to this computer's own check: Windows' certificate functions, or on Linux the
system's list of trusted issuers with `rustls-webpki`.

**Who makes it.** The rustls project (<https://github.com/rustls>), which began the
verifier together with 1Password. `aws-lc-rs` is by Amazon Web Services
(<https://github.com/aws/aws-lc-rs>), on its own C library AWS-LC, which comes from
Google's BoringSSL and OpenSSL.

**Why we trust it.** `rustls` forbids `unsafe`, and `aws-lc-rs` is the cryptography its
makers recommend. The research for issue #178 compared both with the alternatives: Windows'
own TLS, `ring`, and `graviola`, which has no C but is very new. Windows' check also knows
certificates that were withdrawn and those Windows no longer trusts.

**What comes with it.**

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `rustls` | 0.23.49 | TLS | 0, forbidden |
| `rustls-webpki` | 0.103.17 | Reads certificates; on both systems it checks that one lists the server's name, on Linux it decides on all else too | 0 |
| `rustls-pki-types` | 1.16.0 | Types for certificates and names | 2 |
| `untrusted` | 0.9.0 | Reads bytes without going past their end | 0 |
| `subtle` | 2.6.1 | Compares secrets in constant time | 2 |
| `zeroize` | 1.9.2 | Wipes secrets from memory | 16 |
| `once_cell` | 1.21.4 | Values made once | 33 |
| `rustls-platform-verifier` | 0.7.1 | Asks the system about certificates | 18 |
| `windows-sys` | 0.61.2 | Windows' functions (Windows only) | Declarations |
| `rustls-native-certs` | 0.8.5 | Finds trusted issuers (Linux only) | 0 |
| `openssl-probe` | 0.2.2 | Finds their folder (Linux only) | 3 |
| `aws-lc-rs` | 1.20.0 | Cryptography, in Rust around the C library | 329 |
| `aws-lc-sys` | 0.48.0 | The C library | Declarations |

`once_cell` and `windows-sys` were in the project already. Building it also
takes `cc`, `cmake`, `dunce` and `jobserver`, which are not in the program.

**`unsafe` and C.** This is the only C code in what the own engine brings. `aws-lc-sys`
0.48.0 holds about 310,000 lines of it (150,335 in 429 `.c` files and 159,224 in 280 `.h`
files), counted on 2026-12-22 with `wc -l` over the whole package, so with comments, empty
lines, tests and parts that are not built. The 257 `.c` files that the usual build names
(`builder/cc_builder/universal.rs`) have 82,612 of these lines, without the files they
include. Counted in the same way there are 156,545 lines of C++ in 188 `.cc` files, 127 of
them tests, of which the usual build names none, and over a million lines of assembly
(`.S` and `.asm`), written by a program for every kind of processor; one computer uses a
part. It works on keys and on blocks of bytes; `rustls` reads the messages. On a Windows
computer without NASM the build takes 26 assembled files that come ready-made in the
package. With NASM they are built from source, as they are for the packages people get: there
`AWS_LC_SYS_PREBUILT_NASM=0` makes a build without NASM fail. The blocks in the verifier call Windows.

**Past flaws**, from the RustSec database on 2026-12-21. All are fixed in the versions
used, and none in `rustls` was a memory error.

- `rustls` had seven. Two let the other side hang or crash a program
  ([RUSTSEC-2024-0336](https://rustsec.org/advisories/RUSTSEC-2024-0336.html), and
  [RUSTSEC-2024-0399](https://rustsec.org/advisories/RUSTSEC-2024-0399.html) in servers
  only). Five are from 2026: messages taken at the wrong level of encryption
  ([-0285](https://rustsec.org/advisories/RUSTSEC-2026-0285.html)), secrets in debugging
  output ([-0346](https://rustsec.org/advisories/RUSTSEC-2026-0346.html)), data sent to the
  wrong server after a refused encrypted hello
  ([-0347](https://rustsec.org/advisories/RUSTSEC-2026-0347.html)), 1 GiB for a packed
  certificate ([-0348](https://rustsec.org/advisories/RUSTSEC-2026-0348.html)) and later
  connections with weaker keys ([-0349](https://rustsec.org/advisories/RUSTSEC-2026-0349.html)).
- `rustls-webpki` had six, the last in October 2026
  ([-0382](https://rustsec.org/advisories/RUSTSEC-2026-0382.html): it could accept a
  distrusted issuer in between).
- `aws-lc-sys` had five, all from March 2026 (RUSTSEC-2026-0044 to -0048), in its own
  reading of certificates, in PKCS7 and in AES-CCM. `rustls` uses none of these.
- `untrusted` and `once_cell` had one each, in 2018 and 2019.

So this is the library to watch: the daily audit reports a new flaw, and a fix reaches
people only with a release of ours.

**Limits we add.** What TLS keeps for a faster second visit, by which a server can recognise
it, is kept only for one tab and the site it shows, for 15 seconds and at most 64 pieces at a
time (`fetching/src/kept.rs`; the store that comes with it knows no time). A connection that ends
without TLS saying so counts as broken off, never as the end of a page.

**What the check does by itself.** Windows asks the network, over plain HTTP and at the
addresses that the certificate names: for the certificate of an issuer that the server did
not send, and, if a trusted issuer signed it, whether it was withdrawn (OCSP and
revocation lists). This happens before the server is trusted. Any host and port will do;
a test server's certificate made Windows ask at 127.0.0.1, with the path and query it
chose. If nobody says whether a certificate was withdrawn, it counts as good. The verifier
has no switch for any of this: Windows' flag for asking nobody
(`CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL`) is used in its own tests only. The container of the
network process does not stop all of the private part (measured, see `SECURITY.md`). So that
process gives Windows a function of ours to ask with, which contacts public addresses only
(`fetching/src/certificates.rs`). On Linux nobody asks.

**What can change the list of issuers.** On Linux `rustls-native-certs` reads the variables
`SSL_CERT_FILE` and `SSL_CERT_DIR`, and when either is set it uses what they name in place
of the system's list. The network process is started without them, though it exists only on
Windows so far.

**Only in tests.** `rcgen` 0.14.12 makes the certificates of our test server while a test
runs. No program contains it.

## `encoding_rs` 0.8.44, for text encodings

Added on 2026-12-22 to the engine, so to the page program (issue #215).

**What it does here.** It turns the bytes of a page or style sheet into text, from any of
the encodings of the web's encoding standard, and knows their names. The bytes are a
stranger's. `engine/src/encoding.rs` decides which encoding it is.

**Who makes it.** Henri Sivonen of Mozilla (<https://github.com/hsivonen/encoding_rs>). On
crates.io only one account can publish it, which is that author's.

**Why we trust it.** Firefox reads every page with it. It had about 206 million downloads in
the last 90 days, and Mozilla publishes its review. We checked its result for 360,386 characters of five encodings with the public tests
(`engine/tests/html5lib/README.md`), and it is fuzzed every night (`engine/fuzz/README.md`).

**What comes with it.** `cfg-if` was there already.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `encoding_rs` | 0.8.44 | Decoding | 172 |
| `simdutf8` | 0.1.5 | Checking UTF-8 many bytes at a time | 5, and most functions are `unsafe` |
| `core_detect` | 1.0.0 | What the processor can do | 7 |
| `scopeguard` | 1.2.0 | Tidying up when a function ends | 3 |
| `multiversion_no_op` | 1.0.0 | Nothing, on purpose; runs only while building | 0 |
| `rustversion` | 1.0.23 | Which Rust this is; runs only while building | 0 |

Its licence has a part that the others do not: BSD-3-Clause, for the tables taken from the
standard.

**`unsafe` and C.** No C. `unsafe` is there for speed, in the loops over bytes. A fault there would be one in
the page process, which is locked down, and not in the browser.

**Past flaws.** None of the libraries above had an entry in the RustSec database on 2026-12-22.

**Limits we add.** A page comes to it in pieces of at most 16 KiB and a style sheet whole, at
most 4 MiB. A page and its style sheets have at most 32 MiB together before they are decoded.

## `miniz_oxide` 0.9.1 and `crc32fast` 1.5.6, for gzip

Both were in the page program already, for PNG files (`png`). Since 2026-12-22 the engine
uses them itself for packed pages and style sheets (issue #215), and brings no new library
for it.

**What they do here.** `miniz_oxide` unpacks, and `crc32fast` works out the sum that tells
whether a file is whole. The header and the end of a gzip file are read by us
(`engine/src/gzip.rs`).

**Who makes them.** `miniz_oxide` is by the GitHub users Frommi and oyvindln, after Rich
Geldreich's C library (<https://github.com/Frommi/miniz_oxide>); Rust's own standard library unpacks debugging
information with it. `crc32fast` is by Sam Rijs and Alex Crichton
(<https://github.com/srijs/rust-crc32fast>).

**Why we trust them.** Rust programs unpack with `miniz_oxide` wherever no C library is
wanted. Google and Mozilla published reviews of earlier versions of both, which do not reach
these.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `miniz_oxide` | 0.9.1 | Unpacking | 0, forbidden |
| `crc32fast` | 1.5.6 | Checksums | 4 |
| `cfg-if` | 1.0.5 | Choosing code for a system; by the Rust project | 0 |

**`unsafe` and C.** `miniz_oxide` forbids `unsafe`. `crc32fast` has 4 blocks, to use the
processor's instructions for it. No C.

**Past flaws.** None of the three had an entry in the RustSec database on 2026-12-23.

**Limits we add.** `miniz_oxide` has none on how large a file becomes, which can be a thousand
times its size. We give it 64 KiB at a time to fill and stop at 16 MiB for a page, 4 MiB for
a style sheet and 32 MiB for both together. A style sheet stays packed until the page uses
it. The gzip reader is fuzzed every night.

## `harfrust` 0.16.2, for shaping text

In the page program since the own engine's first milestone (issue #130). Recorded on
2026-12-23.

**What it does here.** It chooses and places the letters of a font for a piece of text. The
text is a stranger's. The fonts are the twelve we ship, never a site's.

**Who makes it.** The HarfBuzz project (<https://github.com/harfbuzz/harfrust>). On crates.io
four people can publish it, among them HarfBuzz's author, Behdad Esfahbod. `bytemuck` is by
the GitHub user Lokathor (<https://github.com/Lokathor/bytemuck>), and `bitflags` by the
project of that name (<https://github.com/bitflags/bitflags>).

**Why we trust it.** It is HarfBuzz, which shapes text in Chrome and Firefox, rewritten in Rust
without `unsafe`, and it reads fonts with `read-fonts`, which Google and Mozilla review.
Nobody has published a review of `harfrust` itself. Google reviewed `bytemuck` up to 1.22.0,
and the Bytecode Alliance `bitflags` up to 2.11.1.

**What comes with it.** `skrifa`, `read-fonts` and `font-types`, which read the fonts, are
covered by published reviews.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `harfrust` | 0.16.2 | Shaping | 0, forbidden |
| `bytemuck` | 1.25.2 | Reading a font's bytes as numbers | 102 |
| `bytemuck_derive` | 1.12.1 | Writes code for `bytemuck`; runs only while building | 5 |
| `bitflags` | 2.13.2 | Sets of switches; also for `png` | 0, forbidden |

**`unsafe` and C.** No C. `bytemuck` exists to keep in one place the `unsafe` that treats
bytes as other types: its blocks check sizes and positions first.

**Past flaws.** None of the four had an entry in the RustSec database on 2026-12-23.

**Limits we add.** Text reaches it in pieces of one paragraph, one font and one script at
most. It is fuzzed every night as part of a whole page (`engine/fuzz/README.md`).

## `png` 0.18.1, for pictures

In the page program since the own engine's first milestone (issue #133). Recorded on
2026-12-23.

**What it does here.** It reads PNG files, which are a stranger's, into pixels.

**Who makes it.** The image-rs project (<https://github.com/image-rs/image-png>). `flate2` is
by the Rust project (<https://github.com/rust-lang/flate2-rs>), and `simd-adler32` by Marvin
Countryman (<https://github.com/mcountryman/simd-adler32>).

**Why we trust it.** It forbids `unsafe`. Google reviewed it up to the release candidate of
0.18.0, `flate2` up to 1.1.0 and `simd-adler32` up to 0.3.7. Zcash reviewed `flate2` up to
1.1.5.

**What comes with it.** `fdeflate`, `adler2` and the older `miniz_oxide` 0.8.9 are covered by
published reviews. `crc32fast` and `bitflags` have their rows above.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `png` | 0.18.1 | Reading PNG files | 0, forbidden |
| `flate2` | 1.1.11 | Unpacking, with `miniz_oxide` | 26 |
| `simd-adler32` | 0.3.10 | Checksums | 8 |

**`unsafe` and C.** No C. Most blocks in `flate2` are for C libraries that could take the place
of `miniz_oxide`, which we do not use. Those in `simd-adler32` use the processor's instructions
for many bytes at a time.

**Past flaws.** None of the three had an entry in the RustSec database on 2026-12-23.

**Limits we add.** The size a file claims is checked before room is made for its pixels:
16,384 a side, 64 megapixels, and 256 MiB for all pictures of a page that are decoded at once. Compressed text and
colour profiles are skipped. If it panics, only that picture is missing (`engine/src/image.rs`). It is fuzzed
every night.

## `zune-jpeg` 0.5.17, for JPEG pictures

Added on 2026-12-23 to the engine, so to the page program (issue #216).

**What it does here.** It reads JPEG files, which are a stranger's, into pixels.

**Who makes it.** Caleb Etemesi (<https://github.com/etemesi254/zune-image>). On crates.io only
that account can publish it, and `zune-core`, which holds what the author's libraries share.

**Why we trust it.** The `image` crate reads JPEG files with it, and it had about 101 million
downloads in the last 90 days. Built as we build it, the compiler refuses any `unsafe` in it.
Nobody has published a review of this version. In our tests its pixels are exactly those of
Edge for baseline, progressive, grey and CMYK files and the usual ways to store colour at a
lower resolution, though not for every file that is cut off
(`engine/tests/edge-pictures/README.md`).

We also looked at `jpeg-decoder` 0.3.2: it is only maintained, has `unsafe` of its own and
takes more memory. A library in C was out of the question.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `zune-jpeg` | 0.5.17 | Reading JPEG files | 0 as built here, forbidden |
| `zune-core` | 0.5.5 | Its settings, and reading bytes | 0 |

**`unsafe` and C.** No C. All its `unsafe` is for the processor's instructions for many numbers
at a time, in the features `x86` and `neon`. We leave both out (`engine/Cargo.toml`), and then
it forbids `unsafe`. That also gives the same pixels on every computer. It costs time: 64
megapixels take 0.3 seconds, or 0.7 when progressive. `zune-core` has a setting called
`use_unsafe`, which changes nothing without those features.

**Past flaws.** Neither had an entry in the RustSec database on 2026-12-23. Google's published
review of `zune-jpeg` 0.4.19 rates it `ub-risk-3`, "mild unsoundness". That is about the
`unsafe` code for the processor's instructions, which we leave out. An earlier fault of that
kind, a function that made room for numbers, was taken out in 0.1.1. Version 0.5.15 got some
colours wrong by up to 17 of 255, which 0.5.17 does not. The versions 0.5.18 and 0.5.19, and
`zune-core` 0.5.6, came out on the day of this record; we wait with them.

**Limits we add.** The size a file claims is checked before anything is decoded, as for `png`,
and so is the memory that decoding takes, which `engine/src/image/jpeg.rs` works out from the
header: for 64 megapixels 640 MiB when progressive with three colours and 768 with four, and
over 1 GiB when it is not progressive but has its colours one after another. The picture is
missing if that does not fit beside the page. A file has at most 100 scans, and all of them
together go through at most 500 coefficients for each block of 64 megapixels, because a scan
goes through the whole picture also when the file has no data for it. That is counted from the
starts of the scans before anything is decoded. The largest picture with the ten scans that
programs write for three colours takes 489. With four colours it is 836, so such a file is
missing past about 40 megapixels. If it panics, only that picture is missing. It is fuzzed every night.

## `gif` 0.14.2, for GIF pictures

Added on 2026-12-23 to the engine, so to the page program (issue #216).

**What it does here.** It reads the first frame of GIF files, which are a stranger's. Where the
frame goes and what is transparent is worked out by us (`engine/src/image/gif.rs`).

**Who makes it.** The image-rs project, as for `png` (<https://github.com/image-rs/image-gif>
and <https://github.com/image-rs/weezl>).

**Why we trust it.** The compiler refuses any `unsafe` in either. Each had over 80 million
downloads in the last 90 days, as the `image` crate reads GIF files with them. Google reviewed
`gif` 0.12.1, which does not reach this version.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `gif` | 0.14.2 | Reading GIF files | 0, forbidden |
| `weezl` | 0.1.12 | Unpacking them (LZW) | 0, forbidden |

**`unsafe` and C.** None of either.

**Past flaws.** Neither had an entry in the RustSec database on 2026-12-23.

**Limits we add.** The size is checked first, as for the other two. The library may take 1 MiB
for itself, and hands over one row at a time. If it panics, only that picture is missing. It is
fuzzed every night.

## The rest of ICU4X 2.4.0, for line breaks and addresses

In the page program since the own engine's first milestone (issue #130), and all but the
libraries for line breaks also in the network program and the browser, for addresses.
Recorded on 2026-12-23. `icu_normalizer`, `icu_properties` and their tables are in the record
of `url`.

**What they do here.** `icu_segmenter` says where a line of text may end and what belongs to
one letter. The text is a stranger's. The others hold its tables in a form that needs no
unpacking.

**Who makes them.** The Unicode Consortium's ICU4X project
(<https://github.com/unicode-org/icu4x>). `smallvec` is by the Servo project
(<https://github.com/servo/rust-smallvec>), and `stable_deref_trait` by Robert Grosse
(<https://github.com/storyyeller/stable_deref_trait>).

**Why we trust them.** The makers of the standard wrote them. Mozilla reviewed `icu_segmenter`
up to 2.1.2, `icu_collections`, `icu_locale_core` and `icu_provider` up to 2.1.1, `zerovec` up
to 0.11.4 and `smallvec` up to 1.15.2, and Google earlier versions of the same. No review of
`icu_locale_fallback` and its tables is published in the lists we use.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `icu_segmenter` | 2.4.0 | Line breaks and graphemes | 2 |
| `icu_segmenter_data` | 2.4.0 | Its tables | 125, generated |
| `icu_collections` | 2.4.0 | Sets and tables of characters | 9 |
| `icu_locale_core` | 2.4.0 | Names of languages | 4 |
| `icu_locale_fallback` | 2.4.0 | Which language stands in for another | 1 |
| `icu_locale_fallback_data` | 2.4.0 | Its tables | 12, generated |
| `icu_provider` | 2.4.0 | Finding tables | 13 |
| `litemap` | 0.8.3 | Small sorted maps | 0 |
| `potential_utf` | 0.1.6 | Text that may not be valid | 5 |
| `tinystr` | 0.8.5 | Short text | 17 |
| `writeable` | 0.6.4 | Writing text | 3 |
| `yoke` | 0.8.4 | Data together with what it borrows from | 44 |
| `zerofrom` | 0.1.8 | Borrowing from data | 0 |
| `zerotrie` | 0.2.5 | Finding text in a table | 5 |
| `zerovec` | 0.11.9 | Lists read where they lie | 115 |
| `smallvec` | 1.16.5 | Short lists without a heap; also for `harfrust` | 55 |
| `stable_deref_trait` | 1.2.1 | A promise about where data lies | 0 |

**`unsafe` and C.** No C. `zerovec` and `yoke` are where to look: the first reads numbers and
text straight out of bytes, after checking them once, and the second keeps borrowed data
beside its owner, which Rust cannot check. Here both work on tables and fonts that we
ship, not on what a page sends. `smallvec` holds what comes from pages and manages its memory by
hand.

**Past flaws**, from the RustSec database on 2026-12-23. All are fixed in the versions used.

- `smallvec` had five, all errors in memory:
  [RUSTSEC-2018-0003](https://rustsec.org/advisories/RUSTSEC-2018-0003.html),
  [2018-0018](https://rustsec.org/advisories/RUSTSEC-2018-0018.html),
  [2019-0009](https://rustsec.org/advisories/RUSTSEC-2019-0009.html),
  [2019-0012](https://rustsec.org/advisories/RUSTSEC-2019-0012.html) and
  [2021-0003](https://rustsec.org/advisories/RUSTSEC-2021-0003.html), the last fixed in 1.6.1.
  No other Rust library in the programs had as many of that kind.
- `zerovec` had one before 0.10.4
  ([RUSTSEC-2024-0347](https://rustsec.org/advisories/RUSTSEC-2024-0347.html)): it relied on an
  order of fields that Rust does not promise.
- The others have none.

## What runs only while the programs are built

These write or compile code while the programs are built, and are in neither. They still
matter: one that was tampered with could change a program, or the computer that builds it.
Recorded on 2026-12-23.

**What they do here.** `syn`, `proc-macro2` and `unicode-ident` read Rust code for the others
that write some. `cc`, `cmake`, `find-msvc-tools` and `jobserver` build the C library of
`aws-lc-rs`, and `getrandom` gives `jobserver` a name nobody else has. `libc` names the
system's functions for them, on Linux only.

**Who makes them.** `syn`, `proc-macro2` and `unicode-ident` are by David Tolnay, who also
makes `serde`. `cc`, `cmake`, `find-msvc-tools` and `jobserver` are by the Rust project
(<https://github.com/rust-lang>), as is `libc`, and `getrandom` by the Rust Random project
(<https://github.com/rust-random/getrandom>). `displaydoc` is by Jane Losare-Lusby and Manish
Goregaokar, `synstructure` by Nika Layzell, and the three `-derive` libraries by ICU4X.

**Why we trust them.** Nearly every larger Rust program is built with `syn`, `proc-macro2`,
`unicode-ident` and `cc`. Mozilla
reviewed `proc-macro2` up to 1.0.106, `libc` up to 0.2.176, `cc` up to 1.4.5, `jobserver` up to 0.1.33 and
`synstructure` up to 0.13.2. For `syn` only versions before 3 are reviewed, and for `cmake`
Google's review of 0.1.50 covers running it, not what it builds.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `syn` | 3.0.9 | Reading Rust code | 32 |
| `proc-macro2` | 1.0.107 | Pieces of Rust code | 3 |
| `unicode-ident` | 1.0.27 | Which letters a name may have | 2 |
| `displaydoc` | 0.2.7 | Error texts from comments | 0 |
| `synstructure` | 0.14.0 | Going through the fields of a type | 0 |
| `yoke-derive` | 0.8.4 | Writes code for `yoke` | 5 |
| `zerofrom-derive` | 0.1.8 | Writes code for `zerofrom` | 0 |
| `zerovec-derive` | 0.11.7 | Writes code for `zerovec` | 4 |
| `cc` | 1.11.1 | Runs the C compiler | 30 |
| `cmake` | 0.1.58 | Runs CMake, if `aws-lc-sys` asks for it | 1 |
| `find-msvc-tools` | 0.1.15 | Finds Microsoft's compiler | 40 |
| `jobserver` | 0.1.35 | Limits how much runs at once | 19 |
| `getrandom` | 0.4.3 | Random numbers from the system | 87 |
| `libc` | 0.2.191 | The system's functions (Linux only) | Declarations |

**`unsafe` and C.** `cc` has two C files of a few lines, with which it asks a compiler what it
is. The blocks from `cc` on call the system.

**Past flaws**, from the RustSec database on 2026-12-23: `zerovec-derive` had one before
0.10.3 ([RUSTSEC-2024-0346](https://rustsec.org/advisories/RUSTSEC-2024-0346.html), the same as
in `zerovec`). The others have none.
