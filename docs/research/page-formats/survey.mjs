import { SNAPS, start, open } from './lib.mjs'; import fs from 'node:fs'; import { execFileSync } from 'node:child_process';
const src = fs.readFileSync('survey.js', 'utf8'); const b = await start({ offline: true }); const all = {}; const list = process.argv.slice(2);
for (const s of SNAPS.filter(s => !list.length || list.includes(s.snap))) { const t = await open(b, s); try { all[s.snap] = await t.look(src); console.log(s.snap, Object.keys(all[s.snap].decls).length, Object.keys(all[s.snap].sels).length, all[s.snap].blocked.length); } catch (e) { console.log(s.snap, e.message.slice(0, 300)); } await t.close(); }
await b.close();
const ds = [...new Set(Object.values(all).flatMap(a => [...Object.keys(a.decls), ...Object.keys(a.states).map(x => x.replace(/^\S+ /, ''))]))], ss = [...new Set(Object.values(all).flatMap(a => Object.keys(a.sels)))];
const one = x => x.replace(/\s*\n\s*/g, ' '); fs.writeFileSync('lines.txt', [...ds.map(d => `.x{${one(d)}}`), ...ss.map(s => `${one(s)}{color:red}`)].join('\n') + '\n');
const r = execFileSync('./target/release/pf-own.exe', ['decl', 'lines.txt'], { maxBuffer: 1e9 }).toString().trim().split('\n').map(JSON.parse); const bad = {}; r.forEach((x, i) => { if (x.ignored.length) bad[i < ds.length ? ds[i] : ss[i - ds.length]] = x.ignored; });
fs.writeFileSync('survey.json', JSON.stringify({ all, bad })); console.log(ds.length, ss.length, Object.keys(bad).length); process.exit(0);
