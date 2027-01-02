import fs from 'node:fs'; import { start, tab, sleep } from './cdp.mjs';
export const SNAPS = fs.readdirSync('rec').flatMap(d => { const i = JSON.parse(fs.readFileSync(`rec/${d}/index.json`)); return i.snaps.map(s => ({ dir: d, snap: s.name, url: s.url, scripts: i.scripts })); });
// Opens a recorded page without network and without scripts. `change(html)` and `css(text, url)` may alter what Edge gets.
export async function open(b, s, { width = 1920, height = 1080, scale = 1, change = x => x, css = x => x, drop = () => false } = {}) {
  const t = await tab(b, { scripts: false }); const ix = JSON.parse(fs.readFileSync(`rec/${s.dir}/index.json`)); const by = new Map();
  for (const l of ix.log) { const u = l.url.split('#')[0]; if (l.to) by.set(u, { to: l.to.split('#')[0] }); else if (l.file && l.status === 200 && fs.statSync(`rec/${s.dir}/${l.file}`).size) by.set(u, l); }
  await t.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile: false });
  await t.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
  t.misses = []; t.files = by; const main = s.url.split('#')[0]; let first = true, loaded = false, last = Date.now();
  await t.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  t.on('Page.loadEventFired', () => loaded = true);
  t.on('Fetch.requestPaused', p => { last = Date.now(); const u = p.request.url.split('#')[0]; if (/^(data|blob):/.test(u)) { if (drop(u, 'data')) return t.send('Fetch.failRequest', { requestId: p.requestId, errorReason: 'Failed' }).catch(() => {}); return t.send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {}); }
    let body, type, l; if (first && u === main) { first = false; body = Buffer.from(change(fs.readFileSync(`rec/${s.dir}/${s.snap}.html`, 'utf8').replace(/(<link\b[^>]*?)\scrossorigin(="[^"]*")?/g, '$1').replace(/<link\b/g, '<link crossorigin="anonymous"'))); type = 'text/html; charset=utf-8'; }
    else { l = by.get(u); while (l?.to) l = by.get(l.to); if (l && drop(u, l.mime)) l = 0; if (l) { body = fs.readFileSync(`rec/${s.dir}/${l.file}`); type = l.ct || l.mime; if (/css/.test(type)) { body = Buffer.from(css(body.toString('utf8'), u)); type = 'text/css; charset=utf-8'; } } }
    if (body) t.send('Fetch.fulfillRequest', { requestId: p.requestId, responseCode: 200, responseHeaders: [{ name: 'content-type', value: type }, { name: 'access-control-allow-origin', value: '*' }], body: body.toString('base64') }).catch(() => {}); else { if (l !== 0) t.misses.push(u); t.send('Fetch.failRequest', { requestId: p.requestId, errorReason: 'Failed' }).catch(() => {}); } });
  await t.send('Page.navigate', { url: main }); const end = Date.now() + 15000; while (Date.now() < end && !(loaded && Date.now() - last > 400)) await sleep(30);
  await t.look('document.fonts.ready.then(()=>1)'); return t;
}
export const shot = async (t, f) => { const r = await t.send('Page.captureScreenshot'); const b = Buffer.from(r.data, 'base64'); if (f) fs.writeFileSync(f, b); return b; };
export { start, sleep };
