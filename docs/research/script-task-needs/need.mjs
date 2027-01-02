// node need.mjs NAME...: which groups of page features the steps of a task need (the way of script-needs/ablate.mjs).
// Starts from what #362 found unneeded, if it measured the site (oldout/), and says at which step a missing group stops the task.
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { sites } from './tasks.mjs'; import { groups, without } from './without.mjs';
// BARE=1 asks less: each step has to end as its own test says, but the screen may show other text. Starts from the strict result.
const BARE = process.env.BARE === '1', OUT = BARE ? 'bare' : 'need';
const AT = +(process.env.AT || 5), L = process.argv.slice(2); let at = 0; const names = groups.map(g => g[0]), old = n => { try { return JSON.parse(fs.readFileSync(BARE ? `out/${n}.need.json` : sites[n].starts ? `out/${sites[n].starts}.need.json` : `oldout/${n}.sure.json`)).need; } catch { return null; } };
export const usedBy = docs => new Set(groups.filter(g => docs.some(d => [d.api, d.js, d.detail].some(o => Object.keys(o).some(k => g[2].test(k))))).map(g => g[0]));
async function one(b, name) {
  const full = await visit(b, name, { shot: 'full' }), again = await visit(b, name, { like: full.words }); if (!full.ok || !again.ok) throw new Error('the full page fails: ' + (full.why || again.why || again.broken));
  const probe = await visit(b, name, { probe: true }), used = usedBy(probe.documents), like = BARE ? null : full.words, look = {}; let last;
  const go = (x, o = {}) => visit(b, name, { without: without(x), like, ...o }), ok = async (x, n = 2) => { for (let i = 0; i < n; i++) { last = await go(x); if (last.ok) return true; } return false; };
  const before = old(name), first = before ? names.filter(g => !before.includes(g)) : names.filter(g => !used.has(g)); let gone = [], need = [];
  const must = async g => { const r = last, alone = await go([g]); need.push(g); look[g] = { step: r.failed || 'open', why: String(r.broken || r.why).slice(0, 110), alone: alone.ok ? 'passes alone' : 'fails alone at ' + alone.failed, errors: (r.errors || []).slice(0, 4).map(e => e.slice(0, 140)) }; };
  const startOk = await ok(first); if (startOk) gone = [...first]; else { const un = names.filter(g => !used.has(g)); if (await ok(un)) gone = [...un]; else for (const g of un) if (await ok([...gone, g])) gone.push(g); else await must(g); }
  for (const g of [...(startOk ? [] : first.filter(g => used.has(g))), ...names.filter(g => !first.includes(g))]) { if (gone.includes(g) || need.includes(g)) continue; if (await ok([...gone, g])) gone.push(g); else await must(g); }
  const end = await go(gone, { shot: OUT + 'gone' }), vs = {};
  for (const variant of ['keys', 'zoom']) { const f = await visit(b, name, { variant, shot: 'full' }); let v = null; for (let i = 0; i < 2; i++) { v = await visit(b, name, { variant, without: without(gone), like: BARE ? null : f.words, shot: OUT + 'gone' }); if (v.ok) break; }
    const r = vs[variant] = { full: f.ok, why: f.why, ok: v.ok, failed: v.failed, whyNot: v.why, adds: [] };
    if (f.ok && !v.ok) { const p = await visit(b, name, { variant, probe: true }); const u = [...usedBy(p.documents)].filter(g => gone.includes(g)); let g2 = gone.filter(g => !u.includes(g)); const pass = async x => { for (let i = 0; i < 2; i++) { const w = await visit(b, name, { variant, without: without(x), like: BARE ? null : f.words }); if (w.ok) return true; r.last = w.failed + ': ' + w.why; } return false; };
      if (await pass(g2)) for (const g of u) if (await pass([...g2, g])) g2.push(g); else r.adds.push([g, r.last]); else r.adds.push(['not found', r.last]); } }
  fs.writeFileSync(`out/${name}.${OUT}.json`, JSON.stringify({ name, need, gone, used: [...used], look, startOk, end: end.ok, same: end.same, before, variants: vs, fullSteps: full.done, moves: full.moves, hosts: full.askedHosts, dialogs: full.dialogs }, null, 1));
  console.log(name, 'same set as before', startOk, 'end', end.ok, '|', need.map(g => `${g} [${look[g].step}]${look[g].alone[0] === 'f' ? '!' : ''}`).join(', '), '| new:', before ? need.filter(g => !before.includes(g)).join() : '-', '| gone now:', before ? before.filter(g => !need.includes(g)).join() : '-', '|', JSON.stringify(vs));
}
// One browser; AT sites at a time in tabs of their own. What counts as needed is tried once more by confirm.mjs, one tab at a time.
if (process.argv[1]?.endsWith('need.mjs')) { const b = await start({ offline: true }); console.log('browser', b.pid); await Promise.all([...Array(AT)].map(async () => { while (at < L.length) { const n = L[at++]; try { await one(b, n); } catch (e) { console.log(n, 'FAILED', e.message); } } })); await b.close(); process.exit(0); }
