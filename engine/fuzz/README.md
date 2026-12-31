# Fuzzing

[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) feeds the own engine's HTML, CSS,
PNG, JPEG and GIF readers, its reader of pictures in `data:` addresses, its readers of text in any encoding and of gzip, the reader of web
addresses (`web-address/`), the reader of servers' answers (`fetching/`), the check that
knows a picture by its first bytes (`request-rules/`) and what the browser hears from its
network process and its page processes (`page-bridge/`)
millions of made-up inputs, looking for one that crashes it or takes longer than 10
seconds. The nightly workflow
(`.github/workflows/engine-nightly.yml`) does this for 5 minutes for each reader.
Started by hand it takes as long as `fuzz_seconds` says, on 4 processors; 12 processor-hours
for each reader, which the opening gate asks for (decision record 0014), are
`gh workflow run engine-nightly.yml --ref BRANCH -f fuzz_seconds=10800`.

An input for the encoding reader is the encoding a server names, a new line, and a page or
style sheet; one for the gzip reader is a packed file. Each is shown as a page at once and
byte by byte, which must look and report the same, and as a style sheet. Packed files that
become more than 96 KiB are left out: each would take seconds, and the engine's own tests have
them. So are pages with too many tags for their size, which can become as many lines and boxes
as the engine makes at most (`MOST_STARTED` in `engine/tests/crashes/readers.rs`).

An input for the PNG, JPEG and GIF readers is a file. The engine goes by how a file starts, so
each of the three also tries the other kinds. JPEG and GIF files that say they are larger than
about a million pixels are left out whichever reader is fuzzed, because each would take
seconds, and the engine's own tests have them. So are JPEG files with many scans for their size
(`MOST_SCANNED`): the engine limits what those cost, but a fuzzing build is far slower. One for the `data` reader is what comes after `data:` in the address of a picture.

An input for the address reader is an address and one written on the page there; what is
read must mean the same when it is read again. One for the answer reader is what a server
sends: it is read at once and byte by byte, which must say the same
(`fetching/tests/crashes/reader.rs`). One for the picture check is a file that a server
sends for a picture: all of it is passed on or none of it, however it arrives
(`request-rules/tests/crashes/reader.rs`). One for the network process is what it says
while a page and its files are fetched: whatever that is, every request ends once
(`page-bridge/tests/crashes/network_reader.rs`). One for a page process is what it says
while two pages load: a page is ready and complete once and in that order, and asks only
for files it may have (`page-bridge/tests/crashes/page_reader.rs`). Every other input becomes a small page
that is loaded, laid out, drawn and scrolled
(`engine/tests/crashes/readers.rs`), so fuzzing also reaches what comes after the
readers. The crash tests use the same code.

| Path | What it is |
| --- | --- |
| `run.sh` | Fuzzes one reader; CI runs the same script |
| `targets/` | One program for each reader; the pages they show are the `readers` library (`engine/tests/crashes/readers.rs`) |
| `dictionaries/` | Words of each language, which fuzzing puts into inputs |
| `rust-toolchain.toml` | The nightly Rust that only this folder uses |
| `corpus/`, `artifacts/` | The inputs worth keeping, and those that crashed; not in Git |

The package is a workspace of its own with its own `Cargo.lock`, because fuzzing builds
it only with cargo-fuzz. The Engine (Linux) job in CI checks its formatting and runs
Clippy on it with the repository's Rust. In the nightly workflow the corpus is in the
Actions cache.

## Running it

On Linux (a container will do, best with the repository on its own disk):

```sh
cd engine/fuzz
rustup toolchain install          # the pinned nightly Rust
cargo install cargo-fuzz --locked --version 0.13.2
sh run.sh html                    # or css, png, jpeg, gif, data, address, encoding, gzip, answer, picture, network or page; a number of seconds may follow
```

`JOBS=4` before the command limits it to 4 processors.

## A crash becomes a crash test

1. Take the input: the file in `engine/fuzz/artifacts/<reader>/`, which a failed nightly
   run has as its `fuzz-crash-<reader>` artifact. Its content is made up and nothing in
   it is run.
2. Make it smaller, in this folder:
   `cargo fuzz tmin --fuzz-dir . <reader> artifacts/<reader>/<file>`.
3. Put it into `engine/tests/crashes/<reader>/`, named after what goes wrong and without
   a file extension. `cargo test -p own-engine --test crashes` now fails. An answer goes
   into `fetching/tests/crashes/answer/`, and its test is
   `cargo test -p fetching --features test-server --test crashes`. A picture goes into
   `request-rules/tests/crashes/picture/`, and its test is
   `cargo test -p request-rules --test crashes`. What a network process said goes into
   `page-bridge/tests/crashes/network/`, and its test is
   `cargo test -p page-bridge --test crashes`; for a page process it is the same with
   `page/` in place of `network/`. All run for every pull request that changes
   the engine, on Windows and Linux.
4. Fix the engine. The test passes, and fuzzing starts from that file from now on.

A panic inside the crates that decode pictures is no find: the engine survives it, and the
picture shows as missing.

CI only reads the repository, so it cannot add the crash test itself.
