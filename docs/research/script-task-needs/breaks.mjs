// node breaks.mjs NAME...: the earlier tasks, which work without scripts, with scripts on but something missing.
// Compares every try with the page with scripts (full) and the one without (off): does each step still end well, and is
// there text that both of those show and this one does not? SET=file.json holds the groups of the script list.
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { groups, without } from './without.mjs'; import { usedBy } from './need.mjs';
const V = process.env.V || ''; // '', 'keys' or 'zoom'
const AT = +(process.env.AT || 4), names = groups.map(g => g[0]), BAD = '](;\n';
const js = t => !/\btype\s*=/i.test(t) || /javascript|module/i.test(/\btype\s*=\s*["']?([^"'\s>]+)/i.exec(t)?.[1] || '');
// What a parser that refuses the script leaves behind. `file` says which files, `inline` and `handlers` what stands in the page.
export const refuse = ({ file = () => false, inline = false, handlers = false }) => (e, body, type) => {
  if (type === 'Script' && file(e.url)) return Buffer.from(BAD);
  if (type === 'Document' && (inline || handlers)) { let s = body.toString('utf8'); if (inline) s = s.replace(/(<script\b([^>]*)>)(?=[\s\S])/gi, (m, tag, at) => /\bsrc\s*=/i.test(at) || !js(at) ? tag : tag + BAD); if (handlers) s = s.replace(/(<[a-z][^>]*?\son[a-z]+\s*=\s*)("[^"]*"|'[^']*')/gi, '$1"](;"'); return Buffer.from(s); }
  return body; };
const count = l => { const n = new Map(); for (const w of l || []) n.set(w, (n.get(w) || 0) + 1); return n; };
// Words that both lists have and the third lacks.
export const lost = (off, full, now) => { const a = count(off), b = count(full), c = count(now), r = []; for (const [w, n] of a) { const k = Math.min(n, b.get(w) || 0) - (c.get(w) || 0); for (let i = 0; i < k; i++) r.push(w); } return r; };
const hide = (off, full) => { const a = count(off), b = count(full); let n = 0; for (const [w, k] of a) n += Math.max(0, k - (b.get(w) || 0)); return n; };
async function one(b, name) {
  const o = { all: true, judge: false, variant: V }, full = await visit(b, name, { ...o, shot: 'full' }), off = await visit(b, name, { ...o, scripts: false, shot: 'off' }), probe = await visit(b, name, { ...o, probe: true }), used = [...usedBy(probe.documents)];
  const log = JSON.parse(fs.readFileSync(`rec/${(await import('./tasks.mjs')).sites[name].rec || name}.json`)), files = [...new Set(log.filter(e => e.type === 'Script' && e.status === 200).map(e => e.url))];
  const set = process.env.SET ? JSON.parse(fs.readFileSync(process.env.SET)) : null, tries = [];
  tries.push(['everything fails to parse', { patch: refuse({ file: () => true, inline: true, handlers: true }) }], ['only the files fail to parse', { patch: refuse({ file: () => true }) }], ['only the scripts in the page fail to parse', { patch: refuse({ inline: true, handlers: true }) }]);
  for (const f of files) tries.push(['file ' + f.replace(/^https:\/\//, '').slice(0, 170), { patch: refuse({ file: u => u === f }) }]);
  tries.push(['all 89 groups missing', { without: without(names) }]); if (set) tries.push(['only the groups of the script list', { without: without(names.filter(g => !set.includes(g))) }]);
  tries.push(['the groups it was not seen to use', { without: without(names.filter(g => !used.includes(g))) }]);
  for (const g of used) tries.push(['without ' + g, { without: without([g]) }]);
  // ONLY=words: only the tries whose name holds them, into a file of its own.
  if (process.env.ONLY) tries.splice(0, tries.length, ...tries.filter(t => t[0].includes(process.env.ONLY)));
  const say = r => { const steps = r.words.length, l = [r.start, ...r.words].map((w, i) => lost(i ? off.words[i - 1] : off.start, i ? full.words[i - 1] : full.start, w)); return { ok: r.ok, failed: r.failed, why: r.why, broken: r.broken, steps, lost: l.map(x => x.length), some: l.map(x => x.slice(0, 12).join(' ').slice(0, 90)), errors: r.errors, misses: (r.misses || []).filter(m => / (Document|XHR|Fetch|Script) /.test(m)).slice(0, 5) }; };
  const res = { name, full: { ok: full.ok, failed: full.failed, why: full.why, done: full.done, errors: full.errors, misses: full.misses, hosts: full.askedHosts, requests: full.requests }, off: { ok: off.ok, failed: off.failed, why: off.why, done: off.done, misses: off.misses }, hiddenByScripts: [hide(off.start, full.start), ...full.words.map((w, i) => hide(off.words[i], w))], used, files, tries: {} };
  let at = 0; await Promise.all([...Array(AT)].map(async () => { while (at < tries.length) { const i = at++, [n, how] = tries[i]; res.tries[n] = { ...say(await visit(b, name, { ...o, ...how, shot: 't' + i })), picture: 't' + i }; } }));
  // Whatever did not go as before is tried once more, alone.
  const bad = s => !s.ok || s.broken || s.lost.some(x => x > 3); 
  for (const [i, [n, how]] of tries.entries()) if (bad(res.tries[n])) { const r = await visit(b, name, { ...o, ...how, shot: 't' + i }), s = say(r); s.picture = 't' + i; if (!bad(s)) s.first = res.tries[n].why || res.tries[n].broken || 'lost ' + res.tries[n].lost; res.tries[n] = s; }
  fs.writeFileSync(`out/${name}${V && '-' + V}${process.env.ONLY ? '-only' : ''}.breaks.json`, JSON.stringify(res, null, 1));
  console.log('==', name, 'full', full.ok, full.failed || '', full.why || '', '| off', off.ok, off.failed || '', off.why || '', off.misses.filter(m => /Document/.test(m)).join(), '| used', used.length, 'tries', tries.length, 'hidden by scripts', res.hiddenByScripts.join());
  for (const [n] of tries) { const s = res.tries[n]; if (bad(s) || s.first) console.log('  ', n, '|', s.ok ? 'ok' : 'FAILS at ' + s.failed + ': ' + (s.why || s.broken), '| lost', s.lost.join(), s.some.find(Boolean) || '', '|', s.errors?.slice(0, 2).join(' ; '), '|', s.misses.join(' ; '), s.picture || '', s.first ? '(first: ' + s.first + ')' : ''); }
}
if (process.argv[1]?.endsWith('breaks.mjs')) { for (const n of process.argv.slice(2)) { const b = await start({ offline: true }); try { await one(b, n); } catch (e) { console.log(n, 'FAILED', e.stack); } await b.close(); } process.exit(0); }
