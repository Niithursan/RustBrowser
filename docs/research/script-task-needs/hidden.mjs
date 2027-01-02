// node hidden.mjs: how much of a page that shows without scripts stays hidden when its scripts only half run, and whether a press opens it.
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { without } from './without.mjs'; import { refuse } from './breaks.mjs';
const count = l => { const n = new Map(); for (const w of l) n.set(w, (n.get(w) || 0) + 1); return n; }, more = (a, b) => { const y = count(b); let n = 0; for (const [w, k] of count(a)) n += Math.max(0, k - (y.get(w) || 0)); return n; };
const b = await start({ offline: true }), out = {};
for (const n of ['wikijapan', 'wikiarticle', 'wikiread', 'govnews', 'govread']) { const o = { all: true, judge: false }, off = await visit(b, n, { ...o, scripts: false }), r = out[n] = { without: off.start.length };
  const tries = { full: {}, 'files fail to parse': { patch: refuse({ file: () => true }) }, 'everything fails to parse': { patch: refuse({ file: () => true, inline: true, handlers: true }) }, ...Object.fromEntries((n.startsWith('wiki') ? ['createHTMLDocument', 'requestAnimationFrame', 'URL', 'cloneNode and importNode', 'fragments', 'classList', 'local storage', 'eval and new Function', 'querySelector'] : ['classList', 'matchMedia', 'querySelector', 'append, prepend, before, after, replaceWith']).map(g => ['without ' + g, { without: without([g]) }])) };
  for (const [k, t] of Object.entries(tries)) { const v = await visit(b, n, { ...o, ...t, upTo: 1 }); r[k] = { atOpen: more(off.start, v.start), afterStep1: off.words[0] && v.words[0] ? more(off.words[0], v.words[0]) : null }; }
  console.log(n, JSON.stringify(r)); }
fs.writeFileSync('out/hidden.json', JSON.stringify(out, null, 1)); await b.close(); process.exit(0);
