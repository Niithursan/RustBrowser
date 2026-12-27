# How Edge finds text in a page

Find in page (`engine/src/finding.rs`) should find the same words the same number of times
as Edge. Edge's rules for which letters count as equal come from a comparison built into it,
so they were measured, on 2026-12-26 with Edge 159.0.4402.78 on Windows 11, with
`window.find()`, which searches as the find bar does.

## Which letters are equal

`folds.html` compares letters by themselves and in pairs, and writes into the page, as JSON,
what Edge treats as nothing and what it treats as something else, wherever Unicode's
decompositions and lower case do not say so already. `folds.py` turns that into
`engine/src/finding/folds.rs`. To make it again, in this folder (Edge takes only a whole
address and a whole folder name):

```powershell
& "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe" --headless=new --disable-gpu --user-data-dir="$env:TEMP\edge-find" --virtual-time-budget=100000 --dump-dom "file:///<this folder>/folds.html" | Out-File -Encoding utf8 folds.txt
python folds.py folds.txt ../../src/finding/folds.rs
```

`folds.py` stops if some letter is not folded as in Edge.

## How often words are found

The numbers in `words_are_found_as_often_as_in_edge` (`engine/tests/finding.rs`) were counted
in the same way: each small page was opened in headless Edge and `window.find()` called until
it found nothing more. Left out, because the own engine differs there on purpose or the count
says nothing:

- Text with `user-select: none`: Edge counts it but does not mark it, and `window.find()`
  passes over it. The own engine counts and marks it.
- What stands in `<noscript>` and in `<video>` or `<audio>` for browsers without them: the
  own engine runs no scripts and plays nothing, so it shows that text.
- Text in SVG pictures, which the own engine does not draw.
- A word twice in the label of a button: `window.find()` goes no further after the first.
