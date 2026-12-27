"""Turns what `folds.html` writes in Edge into `engine/src/finding/folds.rs`: see README.md."""
import html
import json
import re
import sys

page = open(sys.argv[1], encoding="utf8").read()
data = json.loads(html.unescape(re.search(r'<pre id="out">(.*?)</pre>', page, re.S)[1]))
assert not data["nbad"] and not data["wrong"], "some letters are not folded as Edge does"
# A Cyrillic letter that is its own in Edge, but also when its breve is a character apart.
data["extra"] = [
    (letter, [0x438, 0x306] if letter in (0x419, 0x439) else text) for letter, text in data["extra"]
]
runs = []
for letter, text in data["extra"]:
    last = runs[-1] if runs else None
    follows = last and letter == last[1] + 1 and len(text) == len(last[2]) == 1
    if follows and text[0] == last[2][0] + letter - last[0]:
        last[1] = letter
    else:
        runs.append([letter, letter, text])


def written(code):
    if code in (0x22, 0x5C):
        return "\\" + chr(code)
    return chr(code) if 0x20 <= code < 0x7F else "\\u{%x}" % code


out = """//! Which letters count as the same when a person looks for text, where Unicode's
//! decompositions and lower case do not say it, and which count as nothing.
//!
//! Generated from the comparison behind Edge's own search: how, is in
//! `engine/tests/edge-find/README.md`. Do not edit by hand.

"""
out += "/// The first and last of characters that count as nothing.\n"
out += "pub static NOTHING: [(u32, u32); %d] = [\n" % len(data["ign"])
out += "".join("    (0x%x, 0x%x),\n" % tuple(run) for run in data["ign"]) + "];\n\n"
out += "/// The first and last of characters with something else in their place: for the first this\n"
out += "/// text, and for each after it the character that many after that.\n"
out += "pub static INSTEAD: [(u32, u32, &str); %d] = [\n" % len(runs)
for first, last, text in runs:
    out += '    (0x%x, 0x%x, "%s"),\n' % (first, last, "".join(map(written, text)))
open(sys.argv[2], "w", encoding="utf8", newline="\n").write(out + "];\n")
