# CSS parsing tests

Tests from [css-parsing-tests](https://github.com/SimonSapin/css-parsing-tests),
copied unchanged from commit `203ce36bffd617db7f118c551e32794561fb273d` (2025-09-24),
which its author dedicated to the public domain (CC0, `LICENSE`). They are read by
`engine/src/css/css_parsing_tests.rs`, which writes the reader's results in the
tests' JSON notation and compares them.

Copied: the 305 CSS syntax cases (`An+B.json`, `blocks_contents.json`,
`component_value_list.json`, `declaration_list.json`, `one_component_value.json`,
`one_declaration.json`, `one_rule.json`, `rule_list.json`, `stylesheet.json`,
`stylesheet_bytes.json`), and the colour cases for the formats the engine supports:
named colours (`color_keywords_3.json`, `color_keywords_4.json`) and hex colours
with and without transparency (`color_hexadecimal_3.json`,
`color_hexadecimal_4.json`). The suite has no `rgb()` cases; the colour reader's own
unit tests cover `rgb()` and `rgba()` with transparency. The other colour files
(`hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`) are not
copied, because the engine does not read those formats yet.

Left out, with its reason:

- The 13 cases of `stylesheet_bytes.json` that expect another encoding than UTF-8
  (from a UTF-16 byte order mark, `@charset`, or the HTTP or page encoding): the
  engine reads style sheets only as UTF-8, like its HTML. The 15 UTF-8 cases run,
  including those where a UTF-8 byte order mark wins over `@charset`.

All 292 other syntax cases and all 566 colour cases pass.

To update, copy the same files from a newer commit, record that commit here and run
`cargo test -p own-engine css`.
