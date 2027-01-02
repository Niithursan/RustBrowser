import { SNAPS, start, open, shot } from './lib.mjs'; import { execFileSync } from 'node:child_process'; import fs from 'node:fs';
const [W, H, S] = [+(process.env.W || 1920), +(process.env.H || 1080), +(process.env.S || 1)], tail = process.env.T || ''; const b = await start({ offline: true });
for (const s of SNAPS.filter(s => process.argv.length < 3 || process.argv.slice(2).some(a => s.snap === a || s.dir === a))) {
  const t = await open(b, s, { width: Math.round(W / S), height: Math.round(H / S), scale: S }); await shot(t, `out/edge-${s.snap}${tail}.png`); const miss = t.misses.length; const sample = t.misses.slice(0, 2).map(x => x.slice(0, 110)); await t.close();
  let own = ''; try { own = execFileSync('./target/release/pf-own.exe', ['page', 'rec/' + s.dir, s.snap, `out/own-${s.snap}${tail}.png`, W, H, S].map(String)).toString(); fs.writeFileSync(`out/own-${s.snap}${tail}.json`, own); } catch (e) { own = 'FAILED ' + e.message.slice(0, 200); }
  console.log(s.snap, 'edge misses', miss, sample.join(' '), own.startsWith('F') ? own : 'refused ' + JSON.stringify([...new Set(JSON.parse(own).refused)].map(r => r.slice(0, 120)).slice(0, 8))); }
await b.close(); process.exit(0);
