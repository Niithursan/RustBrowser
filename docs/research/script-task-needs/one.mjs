// node one.mjs NAME VARIANT GROUP...: one visit without the groups, with pictures (NAME.one.N.png) and the words that the full page has and this one lacks.
import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { without, groups } from './without.mjs'; import { lost } from './breaks.mjs';
const [, , n, v, ...g] = process.argv, variant = v === 'mouse' ? '' : v, b = await start({ offline: true }), full = await visit(b, n, { variant }), no = g[0] === 'all' ? groups.map(x => x[0]) : g;
const r = await visit(b, n, { variant, without: without(no), shot: 'one' }); console.log(n, g.join(), r.ok, r.failed || '', r.why || '', r.errors.slice(0, 4).join(' ; '), '| misses', r.misses.join(' ; ').slice(0, 400));
r.words.forEach((w, i) => console.log(i + 1, 'lacks:', lost(full.words[i], full.words[i], w).slice(0, 50).join(' '), '| has more:', lost(w, w, full.words[i]).slice(0, 30).join(' '))); await b.close(); process.exit(0);
