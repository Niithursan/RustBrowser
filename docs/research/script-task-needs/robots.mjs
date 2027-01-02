// Which addresses a host's robots.txt closes to everybody (or to an agent by our kind of name). The files are
// fetched beforehand into robots/HOST.txt; an empty file stands for a host that has none.
import fs from 'node:fs';
const rules = new Map(), DIR = new URL('./robots/', import.meta.url);
function read(host) {
  if (rules.has(host)) return rules.get(host); let r = null;
  try { const text = fs.readFileSync(new URL(host + '.txt', DIR), 'utf8'); r = []; let on = false, names = true;
    for (const line of text.split(/\r?\n/)) { const m = /^\s*([A-Za-z-]+)\s*:\s*(.*?)\s*(#.*)?$/.exec(line); if (!m) continue; const k = m[1].toLowerCase(), v = m[2];
      if (k === 'user-agent') { if (!names) on = false; names = true; if (v === '*' || /claude|anthropic|ai-agent/i.test(v)) on = true; } else if (k === 'allow' || k === 'disallow') { names = false; if (on && v) r.push([k === 'allow', v]); } else if (k === 'crawl-delay') names = false; } } catch { r = null; }
  rules.set(host, r); return r;
}
const match = (p, path) => new RegExp('^' + p.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\\\$$/, '$')).test(path);
export function closed(address) {
  const u = new URL(address), r = read(u.host); if (r === null) return 'robots.txt not read'; const path = u.pathname + u.search; let best = ['', true];
  for (const [allow, p] of r) if (match(p, path) && (p.length > best[0].length || p.length === best[0].length && allow)) best = [p, allow];
  return best[1] ? '' : 'robots.txt closes ' + best[0];
}
if (process.argv[1]?.endsWith('robots.mjs')) for (const a of process.argv.slice(2)) console.log(closed(a) || 'open', a);
