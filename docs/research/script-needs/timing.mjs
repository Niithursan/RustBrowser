import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './run.mjs';
const out = {}; const L = process.argv.slice(2);
for (const [mode, n] of [['normal', 3], ['interpreter', 2]]) for (const name of L) { const b = await start({ offline: true, jitless: mode === 'interpreter' }); for (let i = 0; i < n; i++) { const r = await visit(b, name, { time: true }); ((out[name] ||= {})[mode] ||= []).push({ ok: r.ok, why: r.why || r.broken, load: r.load, end: r.end }); } await b.close();
  const m = k => out[name][mode].map(r => (r.end?.[k] * 1000) | 0); console.log(mode, name, out[name][mode].map(r => r.ok).join(), 'script', m('ScriptDuration').join(), 'compile', m('V8CompileDuration').join(), 'layout', m('LayoutDuration').join(), 'style', m('RecalcStyleDuration').join(), 'heap MB', out[name][mode].map(r => (r.end?.JSHeapUsedSize / 1e6) | 0).join()); fs.writeFileSync('out/timing.json', JSON.stringify(out)); }
process.exit(0);
