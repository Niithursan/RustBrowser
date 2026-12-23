# html5lib tests

The tokenizer and encoding tests from [html5lib-tests](https://github.com/html5lib/html5lib-tests),
copied unchanged from commit `c5495c539ca8a79c3c5107f5f14010bcff9a35d5`
(2026-11-04) under the MIT licence in `LICENSE`. They are read by
`engine/src/html/html5lib_tokenizer.rs`, which checks every token and every parse
error with its line and column.

The suite holds 6,824 tests (the number ticket #125 gives), which make 7,050 runs:
each test runs once per starting state it lists. The test reads the 7,046 runs
outside `xmlViolation.test`. Left out, each with its reason:

- `tokenizer/xmlViolation.test` (4 runs): it expects the changes of "coercing an
  HTML DOM into an infoset", which the engine never makes.
- The 4 runs whose input holds a lone surrogate (`unicodeCharsProblematic.test`):
  the engine's text is UTF-8, which cannot hold one.

`encoding/` holds the suite's 82 encoding tests without scripts (`tests1.dat`,
`tests2.dat` and `test-yahoo-jp.dat`), read by `engine/src/html/html5lib_encoding.rs`: the
start of a page and the encoding it is in. Where nothing declares one, the suite expects
windows-1252, and so does the test; the engine tries UTF-8 first. Three do not apply
(`tests1.dat`, 54 to 56, counted from 0): they take a `<meta>` inside a script or a style
sheet for a real one. In other browsers and in web-platform-tests
(`html/syntax/charset/in-script.html`) it is none. `encoding/scripted/` needs scripts.

Not copied, because of their size: the pages of web-platform-tests with every character of
Big5, EUC-JP, EUC-KR, ISO-2022-JP and Shift_JIS (`encoding/legacy-mb-*/*_chars*.html`, 20
MB), where a script compares each with its number. On 2026-12-22 all 29 of them were read
once with the engine's code at WPT `4cbaf9e`: 360,351 of 360,386 characters were the one
named beside them. The other 35 are three that these encodings only write in place of
another one (U+00A5, U+203E and U+2212), so they cannot come back. On the same
day the engine found the right encoding for the 29 pages of `html/syntax/charset` that ask
for a page's own; the layout tests run 12 of them, and `engine/tests/encodings.rs` has cases
like the others. The rest of WPT's `encoding/` was not run: it needs scripts, and tests the decoders (`encoding_rs`, which has
tests of its own) rather than what the engine does with them.

To update, copy the `tokenizer/*.test` and `encoding/*.dat` files from a newer commit,
record that commit here and run `cargo test -p own-engine html5lib`.
