// node confirm.mjs NAME...: nothing else running but its four tabs. Takes each group that need.mjs called needed away alone
// (twice if it fails), then everything but the needed groups, in all three ways (mouse, keys, zoom).
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { without } from './without.mjs';
const b = await start({ offline: true }); console.log('browser', b.pid);
for (const n of process.argv.slice(2)) { const r = JSON.parse(fs.readFileSync(`out/${n}.need.json`)), out = { alone: {}, onlyNeeded: {} };
  const full = {}; for (const v of ['mouse', 'keys', 'zoom']) { const o = v === 'mouse' ? {} : { variant: v }; full[v] = await visit(b, n, o); if (!full[v].ok) console.log(n, v, 'full fails', full[v].failed, full[v].why); }
  const go = async (g, v) => { const o = { ...(v === 'mouse' ? {} : { variant: v }), like: full[v].words, without: without(g) }; let x = await visit(b, n, o); if (!x.ok) { const y = await visit(b, n, o); if (y.ok) return { ok: true, wobbly: true }; x = y; } return x.ok ? { ok: true } : { ok: false, failed: x.failed || 'open', why: String(x.broken || x.why).slice(0, 160), errors: (x.errors || []).slice(0, 3).map(e => e.slice(0, 160)), at: x.done }; };
  let i = 0; await Promise.all([...Array(4)].map(async () => { while (i < r.need.length) { const g = r.need[i++]; out.alone[g] = await go([g], 'mouse'); const a = out.alone[g]; console.log(n, '-', g, a.ok ? 'still works' : `stops at "${a.failed}": ${a.why} | ${a.errors.join(' ; ')}`); } }));
  for (const v of ['mouse', 'keys', 'zoom']) { out.onlyNeeded[v] = await go(r.gone, v); console.log(n, v, 'with only the needed groups:', JSON.stringify(out.onlyNeeded[v]).slice(0, 400)); }
  fs.writeFileSync(`out/${n}.confirm.json`, JSON.stringify(out, null, 1)); }
await b.close(); process.exit(0);
