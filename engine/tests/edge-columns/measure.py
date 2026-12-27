"""Measures the cases of cases.txt in Edge and writes its numbers into that file.

    python measure.py

Only what a case has numbers for already is measured, so a new case needs a line for each
thing to be measured: `text`, `scroll` or the `id` of an element.
"""

import html
import json
import pathlib
import re
import subprocess
import tempfile

EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
HERE = pathlib.Path(__file__).resolve().parent
FONT = HERE.parent.parent / "fonts" / "LiberationMono-Regular.ttf"
STYLE = """<!DOCTYPE html><style>@font-face { font-family: LM; src: url('%s') }
    body { margin: 0; font: 10px/20px LM } p, ul, ol { margin: 0; padding: 0 }</style>"""
SCRIPT = """<script>
const frames = [...document.querySelectorAll('iframe')];
const round = numbers => numbers.map(x => Math.round(x * 100) / 100);
const rects = of => [...of.getClientRects()].map(r => round([r.left, r.top, r.width, r.height]));
onload = async () => {
  const all = [];
  for (const frame of frames) {
    const page = frame.contentDocument, found = {text: []};
    await page.fonts.ready;
    for (const element of page.querySelectorAll('[id]')) found[element.id] = rects(element);
    const texts = page.createTreeWalker(page.body, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      if (!texts.currentNode.data.trim()) continue;
      const range = page.createRange();
      range.selectNodeContents(texts.currentNode);
      found.text.push(...rects(range).filter(r => r[2] > 0).map(r => r.slice(0, 2)));
    }
    found.text.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    const box = page.getElementById('c');
    if (box) found.scroll = [[box.scrollWidth, box.scrollHeight]];
    all.push(found);
  }
  const out = document.createElement('pre');
  out.id = 'out';
  out.textContent = JSON.stringify(all);
  document.body.replaceChildren(out);
};
</script>"""


def measure(pages):
    frames = "".join(
        '<iframe width=800 height=600 style="border:0;display:block" srcdoc="%s"></iframe>'
        % html.escape(STYLE % FONT.as_uri() + page)
        for page in pages
    )
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        page = pathlib.Path(folder) / "page.html"
        page.write_text("<!DOCTYPE html><body>" + frames + SCRIPT, encoding="utf-8")
        command = [EDGE, "--headless=new", "--disable-gpu", "--no-first-run"]
        command += ["--allow-file-access-from-files", "--virtual-time-budget=5000"]
        command += ["--user-data-dir=" + folder + "/profile", "--dump-dom", page.as_uri()]
        out = subprocess.run(command, capture_output=True, timeout=120, check=True).stdout
    found = re.search(r'<pre id="out">(.*?)</pre>', out.decode("utf-8"), re.S)
    return json.loads(html.unescape(found.group(1)))


def main():
    file = HERE / "cases.txt"
    cases = [case.splitlines() for case in file.read_text(encoding="utf-8").split("\n\n")]
    cases = [case for case in cases if case]
    out = []
    for case, found in zip(cases, measure([case[1] for case in cases]), strict=True):
        lines = case[:2]
        for line in case[2:]:
            what = line.split(" ")[0]
            rows = ("; ".join(" ".join("%g" % n for n in row) for row in found[what]))
            lines.append((what + " " + rows).rstrip())
        out.append("\n".join(lines))
    file.write_text("\n\n".join(out) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
