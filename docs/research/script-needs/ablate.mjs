// node ablate.mjs NAME...: which page features a task needs. Takes one group after the other away and keeps it
// away while the task still goes well and the screen still shows the words of the full page (base.mjs).
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './run.mjs'; import { groups, without } from './without.mjs';
const L = process.argv.slice(2); let at = 0;
const used = (p, g) => [p.atEnd.api, p.atEnd.js, p.atEnd.detail].some(o => Object.keys(o).some(k => g[2].test(k)));
async function one(name) {
  const b = await start({ offline: true }), p = JSON.parse(fs.readFileSync(`out/${name}.probe.json`)), like = JSON.parse(fs.readFileSync(`out/${name}.words.json`));
  const need = [], look = {}; let last; const go = x => visit(b, name, { without: without(x), like });
  const ok = async x => { for (let i = 0; i < 2; i++) { last = await go(x); if (last.ok) return true; } return false; };
  const unused = groups.filter(g => !used(p, g)).map(g => g[0]); let gone = [...unused]; const order = groups.map(g => g[0]).filter(g => !unused.includes(g));
  const must = async (g, rest) => { const r = last, alone = await go([g]); need.push(g); look[g] = { alone: alone.ok ? 'passes alone' : 'fails alone', why: String(r.broken || r.why).slice(0, 90), errors: (r.errors || []).slice(0, 3).map(e => e.slice(0, 140)) }; };
  if (!(await ok(gone))) { const all = gone; gone = []; for (const g of all) if (await ok([...gone, g])) gone.push(g); else await must(g); }
  for (const g of order) if (await ok([...gone, g])) gone.push(g); else await must(g);
  const end = await visit(b, name, { without: without(gone), like, shot: 'gone' });
  fs.writeFileSync(`out/${name}.sure.json`, JSON.stringify({ name, need, gone, unused, look, end: end.ok, same: end.same }, null, 1)); console.log(name, 'end', end.ok, '|', need.map(g => g + (look[g].alone === 'fails alone' ? '!' : '')).join(', ')); await b.close();
}
await Promise.all([...Array(7)].map(async () => { while (at < L.length) { const n = L[at++]; try { await one(n); } catch (e) { console.log(n, 'FAILED', e.message); } } })); process.exit(0);
