"""PROTOTYPE, throwaway. Puts the browser's real toolbar page and a simulated
page area into one HTML file and opens it.

    python experiments/own-engine/opening-prototype/build.py [--no-open]
"""
import pathlib, re, sys, webbrowser

here = pathlib.Path(__file__).resolve().parent
toolbar = (here.parents[2] / "src/ui/toolbar.html").read_text(encoding="utf-8")
# The browser serves the toolbar under a policy that forbids what a prototype needs.
toolbar = re.sub(r'<meta http-equiv="Content-Security-Policy"[^>]*>', "", toolbar)
shim = "<script>window.ipc={postMessage:m=>setTimeout(()=>window.host&&host(JSON.parse(m)))};</script>"
css = f"<style>{(here / 'prototype.css').read_text(encoding='utf-8')}</style>"
js = f"<script>{(here / 'prototype.js').read_text(encoding='utf-8')}</script>"
head, body = toolbar.split("</head>", 1)
at = body.rindex("</body>") if "</body>" in body else len(body)
out = here / "opening-prototype.html"
out.write_text(head + shim + css + "</head>" + body[:at] + js + body[at:], encoding="utf-8")
print(out)
if "--no-open" not in sys.argv:
    webbrowser.open(out.as_uri())
