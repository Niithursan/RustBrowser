// Finds where the text and the pictures of the page are and what a person sees of them.
// The program runs it in the system engine, once the page has loaded (src/recording.rs has
// the meaning of what it gives). The page's own scripts are off.
(() => {
  const round = (n) => Math.round(n * 100) / 100;
  const root = document.documentElement;
  // Otherwise some elements could not be found at a point. This moves nothing.
  const sheet = new CSSStyleSheet();
  sheet.replaceSync("*, ::before, ::after { pointer-events: auto !important }");
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  scrollTo({ left: 0, top: 0, behavior: "instant" });

  // Everything that has a place, to be looked at while the page scrolls by.
  const looked = [];
  const look = (element, rect, measure) => {
    const place = {
      at: [rect.x + scrollX, rect.y + scrollY, rect.width, rect.height].map(round),
      shown: "outside",
    };
    const style = getComputedStyle(element);
    const seen = style.visibility === "visible" && opacity(element) > 0;
    if (!seen || !rect.width || !rect.height) place.shown = "invisible";
    else looked.push({ element, place, measure, done: false });
    return place;
  };
  const opacities = new Map([[null, 1]]);
  function opacity(element) {
    if (!opacities.has(element)) {
      const own = Number(getComputedStyle(element).opacity);
      opacities.set(element, own * opacity(element.parentElement));
    }
    return opacities.get(element);
  }

  // The element whose box text is in: one with `display: contents` has none.
  const boxed = (element) => {
    while (getComputedStyle(element).display === "contents" && element.parentElement) {
      element = element.parentElement;
    }
    return element;
  };

  // Whether it is in a closed `<details>`. The engine still names a place for that. Asking
  // for the style of anything in there would make it load pictures that nobody sees.
  const isClosed = (part) => {
    const element = part.parentElement;
    for (let box = element?.closest("details"); box; box = box.parentElement?.closest("details")) {
      const summary = [...box.children].find((child) => child.localName === "summary");
      if (!box.open && !summary?.contains(part)) return true;
    }
    return false;
  };

  // Text, word by word.
  const texts = [];
  const range = document.createRange();
  const walker = document.createTreeWalker(document.body ?? root, NodeFilter.SHOW_TEXT);
  const unread = new Set(["SCRIPT", "STYLE", "TEMPLATE", "TEXTAREA", "OPTION", "TITLE"]);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const element = node.parentElement;
    if (!element || unread.has(element.tagName) || !/[^ \t\n\r\f]/.test(node.data)) continue;
    const closed = isClosed(node);
    const box = closed ? element : boxed(element);
    const gone = closed || !box.checkVisibility();
    const text = {
      element: element.localName,
      link: element.closest("a[href]")?.href ?? null,
      size: closed ? null : round(parseFloat(getComputedStyle(element).fontSize)),
      contrast: null,
      over_picture: false,
      words: [],
    };
    for (const word of node.data.matchAll(/[^ \t\n\r\f]+/g)) {
      const [start, end] = [word.index, word.index + word[0].length];
      const rects = () => {
        range.setStart(node, start);
        range.setEnd(node, end);
        return [...range.getClientRects()];
      };
      const pieces = gone ? [] : rects();
      if (!pieces.length) text.words.push([word[0], null]);
      pieces.forEach((rect, piece) => {
        const place = look(box, rect, () => rects()[piece]);
        if (looked.at(-1)?.place === place) looked.at(-1).text = text;
        text.words.push([piece ? "" : word[0], place]);
      });
    }
    texts.push(text);
  }

  // Pictures of the contents, those behind elements, and drawings in the page itself.
  const pictures = [];
  for (const element of root.querySelectorAll("*")) {
    if (isClosed(element)) continue;
    const style = getComputedStyle(element);
    const picture = element.matches("img, input[type=image]");
    const drawing = element.localName === "svg" && !element.parentElement?.closest("svg");
    const behind = [...style.backgroundImage.matchAll(/url\("(.*?)"\)/g)];
    if (!picture && !drawing && !behind.length) continue;
    const rect = element.getBoundingClientRect();
    if (!element.getClientRects().length || !element.checkVisibility()) continue;
    const place = () => look(element, rect, () => element.getBoundingClientRect());
    if (picture) {
      const own = element.complete && element.naturalWidth > 0;
      pictures.push({
        kind: "image",
        address: element.currentSrc || element.src,
        alt: element.getAttribute("alt"),
        own: own ? [element.naturalWidth, element.naturalHeight] : null,
        place: place(),
      });
    }
    if (drawing) {
      pictures.push({ kind: "drawing", address: "", alt: null, own: null, place: place() });
    }
    for (const [, address] of behind) {
      pictures.push({ kind: "background", address, alt: null, own: null, place: place() });
    }
  }

  // Colours as [red, green, blue, opacity].
  const colour = (text) => {
    const numbers = text.match(/[\d.]+/g)?.map(Number) ?? [0, 0, 0, 0];
    if (!text.startsWith("rgb")) return null;
    return numbers.length < 4 ? [...numbers, 1] : numbers;
  };
  const over = (front, back) => {
    const alpha = front[3] + back[3] * (1 - front[3]);
    const mix = (i) => (front[i] * front[3] + back[i] * back[3] * (1 - front[3])) / alpha;
    return alpha ? [mix(0), mix(1), mix(2), alpha] : [0, 0, 0, 0];
  };
  const light = (c) => {
    const [r, g, b] = c.map((n) => {
      const share = n / 255;
      return share <= 0.04045 ? share / 12.92 : ((share + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  // How the text stands out from the colours below it at that point, and whether any
  // element there has a picture, which may be behind the text or only beside it.
  const contrast = (text, element, below) => {
    let back = [0, 0, 0, 0];
    for (const other of [...below, document.body, root]) {
      if (!other || back[3] >= 0.999) break;
      const style = getComputedStyle(other);
      const own = colour(style.backgroundColor);
      if (!own) return;
      if (style.backgroundImage !== "none" || other.matches("img, video, canvas, svg")) {
        text.over_picture = true;
      }
      back = over(back, [own[0], own[1], own[2], own[3] * opacity(other)]);
    }
    back = over(back, [255, 255, 255, 1]);
    const own = colour(getComputedStyle(element).webkitTextFillColor);
    if (!own) return;
    const front = over([own[0], own[1], own[2], own[3] * opacity(element)], back);
    const [a, b] = [light(front), light(back)];
    text.contrast = round((Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05));
  };
  // Whether an element in front hides what is behind it.
  const hides = (element) => {
    if (opacity(element) < 0.5) return false;
    if (element.matches("img, video, canvas, iframe, object, embed")) return true;
    const style = getComputedStyle(element);
    return style.visibility === "visible" && (colour(style.backgroundColor)?.[3] ?? 1) >= 0.5;
  };

  // Once over the whole page, a screen at a time.
  // In old pages (quirks mode) the body stands for the window, not the root element.
  const view = document.scrollingElement ?? root;
  const [width, height, wide, long] =
    [view.clientWidth, view.clientHeight, view.scrollWidth, view.scrollHeight];
  looked.sort((a, b) => a.place.at[1] - b.place.at[1]);
  for (let top = 0; ; top += height / 2) {
    scrollTo({ left: 0, top, behavior: "instant" });
    const last = scrollY + height >= long - 1 || top > long;
    for (const one of looked) {
      if (one.done) continue;
      const rect = one.measure();
      if (!rect) continue;
      const [x, y] = [rect.x + rect.width / 2, rect.y + rect.height / 2];
      if (y >= height && one.place.at[1] > scrollY + 2 * height) break;
      if (y < 0 || y >= height || x < 0) continue;
      // Points are rounded, so that one in the last pixel can be past the edge.
      if (y >= height - 1 && !last) continue;
      if (x >= width) {
        // Reached by scrolling sideways, or not at all.
        one.done = x + scrollX < wide;
        if (one.done) scrollTo({ left: x - width / 2, top, behavior: "instant" });
        else continue;
      }
      one.done = true;
      const there = scrollX ? one.measure() : rect;
      const found = document.elementsFromPoint(
        there.x + there.width / 2, there.y + there.height / 2);
      if (scrollX) scrollTo({ left: 0, top, behavior: "instant" });
      const at = found.indexOf(one.element);
      if (at < 0) one.place.shown = "cut";
      else if (found.slice(0, at).some((e) => !one.element.contains(e) && hides(e))) {
        one.place.shown = "covered";
      } else {
        one.place.shown = "yes";
        if (one.text && one.text.contrast === null) {
          contrast(one.text, one.element, found.slice(at));
        }
      }
    }
    if (last) break;
  }
  scrollTo({ left: 0, top: 0, behavior: "instant" });
  document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);

  return {
    title: document.title,
    quirks: document.compatMode === "BackCompat",
    area: [width, height],
    page: [wide, long],
    texts,
    pictures,
  };
})()
