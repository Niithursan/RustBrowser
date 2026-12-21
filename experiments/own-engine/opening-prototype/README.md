# Opening real sites in the own engine

PROTOTYPE, not for main. Question: how do opening, loading, refusals and "Open in system engine" look and behave in an own-engine tab?

Run `python experiments/own-engine/opening-prototype/build.py`. It puts the browser's real toolbar page and a simulated page area into one HTML file and opens it. Every site, delay and failure is made up; nothing is fetched. The pink bar switches variants (`?variant=A`, `B`, `C`) and situations.

- A: "Own engine" in the address line, refusals as a full page in the tab.
- B: a strip under the address line that also holds refusals; the page before stays.
- C: a mark on the tab and a button beside the address line; refusals in a card, the page before stays.

Verdict (owner, 2026-12-21): A as it is, without C's tab mark. A bad certificate's page offers only "Try again", typed words get a page offering a search in the system engine, a page that forwards by itself always asks, and a link asking for a new window opens a new own-engine tab. These four are what the prototype already does.
