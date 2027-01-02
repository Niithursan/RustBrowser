# Typing and form controls in the own engine

PROTOTYPE, not for main. Question (issue #368): how do typing, form controls and the browser's questions about forms look and behave in an own-engine tab, and who draws them?

Run `python experiments/own-engine/forms-prototype/build.py`. It puts the browser's real toolbar page and a simulated page area into one HTML file and opens it. The page area holds no real form controls: caret, marking, undo and lists are made by the prototype. Nothing is sent anywhere.

The pink bar switches the controls (`?variant=`) and, apart from them, the browser's questions (`&ask=`).

- A: the page process draws everything, lists included, which end at the page area's edge.
- B: the page process draws fields and caret; the browser draws lists in its own style, also past the page area's edge.
- C: the browser lays a Windows edit box over the field being typed in; lists get a search box.
- Questions 1: a card under the address. 2: a full page. 3: a bar under the toolbar.

Not shown: input methods for other languages, Narrator, narrow windows, fields inside boxes that scroll.

`edge-keys.py` asks the installed Edge (headless) how its own controls answer keys.

Verdict (owner, 2027-01-01): A, with questions as a card under the address (1). The full answer is in issue #368.
