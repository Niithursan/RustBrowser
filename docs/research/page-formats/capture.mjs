// Opens pages live, once, slowly, and keeps every answer and the page after each step.
import fs from 'node:fs'; import { start, tab, sleep } from './cdp.mjs'; import { hands } from './run.mjs';
const SNAP = fs.readFileSync(new URL('./snap.js', import.meta.url), 'utf8');
const OK = /(^|\.)(gov\.uk|duckduckgo\.com|debian\.org|wikipedia\.org|wikimedia\.org|archlinux\.org|crontab\.guru|cronitor\.io|rust-lang\.org|go\.dev|golang\.org|crates\.io|python\.org|ycombinator\.com|fonts\.googleapis\.com|fonts\.gstatic\.com)$/;
const robots = new Map();
async function rules(host) { if (!robots.has(host)) robots.set(host, (async () => { try { const r = await fetch(`https://${host}/robots.txt`, { headers: { 'user-agent': 'GenericReader/1.0' } }); if (!r.ok || /html/.test(r.headers.get('content-type') || '')) return []; const out = []; let mine = false, heads = false; for (let l of (await r.text()).split(/\r?\n/)) { l = l.replace(/#.*/, '').trim(); const m = /^([\w-]+)\s*:\s*(.*)$/.exec(l); if (!m) continue; const k = m[1].toLowerCase(); if (k === 'user-agent') { if (!heads) mine = false; heads = true; if (m[2] === '*') mine = true; } else { heads = false; if (mine && /^(dis)?allow$/.test(k) && m[2]) out.push([k === 'allow', m[2]]); } } return out; } catch { return []; } })()); return robots.get(host); }
async function allowed(u) { const x = new URL(u); if (!OK.test(x.hostname)) return 'other host'; const p = x.pathname + x.search; let best = [true, '']; for (const [ok, r] of await rules(x.hostname)) { const re = new RegExp('^' + r.replace(/[.+?^{}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\$$/, '$').replace(/\\\$$/, '$')); if (re.test(p) && r.length >= best[1].length) best = [ok, r]; } return best[0] ? '' : 'robots.txt ' + best[1]; }
const quiet = async (net, ms = 1500, most = 25000) => { const end = Date.now() + most; let since = Date.now(); while (Date.now() < end) { if (net.size) since = Date.now(); else if (Date.now() - since > ms) return; await sleep(50); } };
const sites = (await import('./tasks.mjs')).default;
for (const name of process.argv.slice(2)) {
  const site = sites[name], b = await start(), t = await tab(b, { scripts: site.scripts }), log = [], open = new Map(), jobs = [], refused = []; let n = 0;
  await t.send('Network.enable', { maxTotalBufferSize: 4e8, maxResourceBufferSize: 1e8 }); await t.send('Network.setBypassServiceWorker', { bypass: true });
  await t.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
  await t.send('Fetch.enable', { patterns: [{ urlPattern: 'http*' }] }); const limits = (site.limits || []).map(([re, k]) => [re, k]);
  t.on('Fetch.requestPaused', async p => { let why = await allowed(p.request.url); for (const l of limits) if (l[0].test(p.request.url) && --l[1] < 0) why = 'enough'; const have = site.have?.(p.request.url);
    if (have) return t.send('Fetch.fulfillRequest', { requestId: p.requestId, responseCode: 200, responseHeaders: [{ name: 'content-type', value: have.type }], body: have.body.toString('base64') }).catch(() => {});
    if (why) { refused.push([why, p.request.url.slice(0, 150)]); t.send('Fetch.failRequest', { requestId: p.requestId, errorReason: 'BlockedByClient' }).catch(() => {}); } else t.send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {}); });
  t.on('Network.requestWillBeSent', p => { if (!/^http/.test(p.request.url)) return; const was = open.get(p.requestId); if (p.redirectResponse && was) log.push({ ...was, status: p.redirectResponse.status, to: p.request.url }); open.set(p.requestId, { url: p.request.url, method: p.request.method, type: p.type }); });
  t.on('Network.responseReceived', p => { const r = open.get(p.requestId); if (r) Object.assign(r, { status: p.response.status, mime: p.response.mimeType, ct: p.response.headers['content-type'] || p.response.headers['Content-Type'], type: p.type }); });
  t.on('Network.loadingFailed', p => { const r = open.get(p.requestId); open.delete(p.requestId); if (r) log.push({ ...r, failed: p.errorText }); });
  t.on('Network.loadingFinished', p => { const r = open.get(p.requestId); open.delete(p.requestId); if (!r) return; r.size = p.encodedDataLength; jobs.push(t.send('Network.getResponseBody', { requestId: p.requestId }).then(x => { r.file = String(n++).padStart(4, '0'); fs.writeFileSync(`rec/${name}/${r.file}`, Buffer.from(x.body, x.base64Encoded ? 'base64' : 'utf8')); log.push(r); }, e => log.push({ ...r, lost: String(e) }))); });
  fs.rmSync(`rec/${name}`, { recursive: true, force: true }); fs.mkdirSync(`rec/${name}`, { recursive: true });
  const h = hands(t), snaps = [];
  h.go = async url => { const why = await allowed(url); if (why) throw new Error(url + ' ' + why); await sleep(2500); await t.send('Page.navigate', { url }); await sleep(800); await quiet(open); };
  h.rest = ms => quiet(open, ms); h.sleep = sleep;
  h.snap = async s => { await quiet(open, 1000); const r = await t.look(`(${SNAP})(${site.scripts})`); fs.writeFileSync(`rec/${name}/${s}.html`, r.html); delete r.html; snaps.push({ name: s, ...r }); const p = await t.send('Page.captureScreenshot'); fs.writeFileSync(`out/live-${s}.png`, Buffer.from(p.data, 'base64')); console.log(name, s, r.url, JSON.stringify(r.info), r.title.slice(0, 50)); };
  try { await site.run(h); } catch (e) { console.log(name, 'FAILED', e.message); const p = await t.send('Page.captureScreenshot').catch(() => 0); if (p) fs.writeFileSync(`out/live-${name}-failed.png`, Buffer.from(p.data, 'base64')); }
  await Promise.all(jobs); fs.writeFileSync(`rec/${name}/index.json`, JSON.stringify({ name, scripts: site.scripts, when: new Date().toISOString(), version: b.version.product, agent: b.version.userAgent, snaps, log, refused }, null, 1));
  console.log(name, log.length, 'answers', JSON.stringify(log.filter(l => l.failed || l.status >= 400).map(l => [l.status, l.failed, l.url.slice(0, 90)]).slice(0, 6)), 'refused', JSON.stringify([...new Set(refused.map(r => r[0] + ' ' + new URL(r[1]).hostname + (r[0] === 'other host' ? '' : new URL(r[1]).pathname)))].slice(0, 12)));
  await t.close(); await b.close();
}
process.exit(0);
