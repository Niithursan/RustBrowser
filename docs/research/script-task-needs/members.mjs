// node members.mjs: which members of the page's objects the groups new against #362 stand for, in the tasks that need them.
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { groups } from './without.mjs';
const WANT = { crates: ['canvas 2D', 'MutationObserver', 'ResizeObserver', 'IntersectionObserver', 'Intl', 'scrolling by scripts', 'getComputedStyle', 'sizes and places of boxes'], rustbook: ['session storage', 'scrolling by scripts'], govuk: ['document.cookie'], wikisearch: ['SVG elements by script'], govnews: ['document.cookie'] };
const b = await start({ offline: true }), out = {};
for (const [n, gs] of Object.entries(WANT)) { const r = await visit(b, n, { probe: true }), m = {}; for (const d of r.documents) for (const o of [d.api, d.js, d.detail]) for (const [k, v] of Object.entries(o || {})) m[k] = (m[k] || 0) + (typeof v === 'number' ? v : 1);
  out[n] = Object.fromEntries(gs.map(g => { const re = groups.find(x => x[0] === g)[2]; return [g, Object.fromEntries(Object.entries(m).filter(([k]) => re.test(k) && !/^(sel|event):/.test(k)))]; })); console.log(n, r.ok, JSON.stringify(out[n])); }
fs.writeFileSync('out/members.json', JSON.stringify(out, null, 1)); await b.close(); process.exit(0);
