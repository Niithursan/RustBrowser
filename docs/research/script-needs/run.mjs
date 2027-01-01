import fs from 'node:fs'; import { start, tab, sleep } from './cdp.mjs'; import { sites } from './sites.mjs';
const PROBE = fs.readFileSync(new URL('./probe.js', import.meta.url), 'utf8');
const REC = new URL('./rec/', import.meta.url), OUT = new URL('./out/', import.meta.url); for (const d of [REC, OUT]) fs.mkdirSync(d, { recursive: true });
const file = (d, n) => new URL(encodeURIComponent(n), d);
const textOf = (b, b64) => Buffer.from(b, b64 ? 'base64' : 'utf8');

export async function record(t, log) {
  await t.send('Network.enable', { maxTotalBufferSize: 4e8, maxResourceBufferSize: 1e8 });
  await t.send('Network.setBypassServiceWorker', { bypass: true });
  const reqs = new Map(); const jobs = [];
  t.on('Network.requestWillBeSent', p => {
    if (p.redirectResponse) { const r = reqs.get(p.requestId); if (r) log.push({ ...r, status: p.redirectResponse.status, headers: p.redirectResponse.headers, body: '', size: p.redirectResponse.encodedDataLength }); }
    if (/^(data|blob|about|chrome)/.test(p.request.url)) return;
    reqs.set(p.requestId, { url: p.request.url, method: p.request.method, post: p.request.postData, type: p.type, at: p.timestamp });
  });
  t.on('Network.responseReceived', p => { const r = reqs.get(p.requestId); if (r) Object.assign(r, { status: p.response.status, headers: p.response.headers, mime: p.response.mimeType, type: p.type, protocol: p.response.protocol }); });
  t.on('Network.webSocketCreated', p => log.push({ type: 'WebSocket', url: p.url }));
  t.on('Network.eventSourceMessageReceived', p => log.push({ type: 'EventSourceMessage', url: '' }));
  t.on('Network.loadingFailed', p => { const r = reqs.get(p.requestId); if (r) { log.push({ ...r, failed: p.errorText || p.blockedReason }); reqs.delete(p.requestId); } });
  t.on('Network.loadingFinished', p => { const r = reqs.get(p.requestId); if (!r) return; reqs.delete(p.requestId); r.size = p.encodedDataLength;
    jobs.push(t.send('Network.getResponseBody', { requestId: p.requestId }).then(x => log.push({ ...r, body: x.body, b64: x.base64Encoded }), e => log.push({ ...r, body: '', lost: String(e) }))); });
  return { open: () => reqs.size, done: () => Promise.all(jobs) };
}

const key = (m, u) => m + ' ' + u, bare = u => u.split(/[?#]/)[0];
export async function replay(t, log, misses) {
  const by = new Map(), loose = new Map(); const add = (m, k, e) => m.has(k) ? m.get(k).push(e) : m.set(k, [e]);
  for (const e of log) if (e.status && e.method) { const u = e.url.split('#')[0]; add(by, key(e.method, u), e); add(loose, key(e.method, bare(u)), e); }
  const next = l => l.length > 1 ? l.shift() : l[0]; let open = 0;
  await t.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  t.on('Fetch.requestPaused', async p => { open++;
    const u = p.request.url.split('#')[0], m = p.request.method, l = by.get(key(m, u)) || loose.get(key(m, bare(u)));
    const origin = p.request.headers.Origin || p.request.headers.origin;
    try {
      if (/^(data|blob):/.test(u)) await t.send('Fetch.continueRequest', { requestId: p.requestId });
      else if (!l && m === 'OPTIONS') await t.send('Fetch.fulfillRequest', { requestId: p.requestId, responseCode: 204, responseHeaders: [['access-control-allow-origin', origin || '*'], ['access-control-allow-credentials', 'true'], ['access-control-allow-methods', 'GET,POST,PUT,PATCH,DELETE'], ['access-control-allow-headers', p.request.headers['Access-Control-Request-Headers'] || p.request.headers['access-control-request-headers'] || '*']].map(([name, value]) => ({ name, value })) });
      else if (!l) { misses.push(m + ' ' + u.slice(0, 160)); await t.send('Fetch.failRequest', { requestId: p.requestId, errorReason: 'ConnectionRefused' }); }
      else { const e = next(l); const hs = Object.entries(e.headers || {}).filter(([k]) => !/^(content-encoding|content-length|transfer-encoding|set-cookie|strict-transport-security|alt-svc|clear-site-data|report-to|nel)$/i.test(k)).flatMap(([name, value]) => value.split('\n').map(v => ({ name, value: v })));
        await t.send('Fetch.fulfillRequest', { requestId: p.requestId, responseCode: e.status, responseHeaders: hs, body: e.b64 ? e.body : Buffer.from(e.body || '').toString('base64') }); }
    } catch {} open--; });
  return { open: () => open };
}

export function hands(t) {
  const at = async s => { const r = await t.look(`(()=>{const e=${s.startsWith('js:') ? s.slice(3) : `document.querySelector(${JSON.stringify(s)})`};if(!e)return null;const q=e.getBoundingClientRect();if(q.top<0||q.bottom>innerHeight)e.scrollIntoView({block:'center',behavior:'instant'});const r=e.getClientRects()[0]||e.getBoundingClientRect();return[r.left+r.width/2,r.top+r.height/2,r.width]})()`); if (!r) throw new Error('no element ' + s); return r; };
  const mouse = (type, x, y, buttons = 0) => t.send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' && !buttons ? 'none' : 'left', buttons, clickCount: type === 'mouseMoved' ? 0 : 1 });
  const KEYS = { Enter: [13, '\r'], ArrowDown: [40], ArrowLeft: [37], ArrowRight: [39], ArrowUp: [38], Escape: [27], Tab: [9] };
  const h = { sleep, eval: x => t.eval(x), look: x => t.look(x), at,
    async click(s) { const [x, y] = await at(s); await h.clickAt(x, y); },
    async clickAt(x, y) { await mouse('mouseMoved', x, y); await mouse('mousePressed', x, y, 1); await mouse('mouseReleased', x, y); await sleep(50); },
    async drag(x1, y1, x2, y2) { await mouse('mouseMoved', x1, y1); await mouse('mousePressed', x1, y1, 1); for (let i = 1; i <= 8; i++) { await mouse('mouseMoved', x1 + (x2 - x1) * i / 8, y1 + (y2 - y1) * i / 8, 1); await sleep(25); } await mouse('mouseReleased', x2, y2); await sleep(50); },
    async type(text, gap = 90) { for (const c of text) { const code = c >= 'a' && c <= 'z' ? 'Key' + c.toUpperCase() : c >= '0' && c <= '9' ? 'Digit' + c : undefined; const vk = c.toUpperCase().charCodeAt(0); await t.send('Input.dispatchKeyEvent', { type: 'keyDown', text: c, key: c, code, windowsVirtualKeyCode: /[a-z0-9 ]/i.test(c) ? vk : 0 }); await t.send('Input.dispatchKeyEvent', { type: 'keyUp', key: c, code, windowsVirtualKeyCode: /[a-z0-9 ]/i.test(c) ? vk : 0 }); await sleep(gap); } },
    async key(k, modifiers = 0) { const [vk, text] = KEYS[k] || [k.toUpperCase().charCodeAt(0)]; const q = { key: k, code: KEYS[k] ? k : 'Key' + k.toUpperCase(), windowsVirtualKeyCode: vk, modifiers }; await t.send('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', text, ...q }); await t.send('Input.dispatchKeyEvent', { type: 'keyUp', ...q }); await sleep(50); },
    async until(x, ms = 12000) { const end = Date.now() + ms; while (Date.now() < end) { try { if (await (x.startsWith('page:') ? t.eval(x.slice(5), { user: false }) : t.look(x))) return true; } catch {} await sleep(100); } throw new Error('never: ' + x.slice(0, 120)); } };
  return h;
}

const picture = (t, n) => Promise.race([t.send('Page.captureScreenshot').then(r => fs.writeFileSync(file(OUT, n), Buffer.from(r.data, 'base64'))), sleep(9000)]).catch(() => {});
async function settle(net, loaded, { quiet = 1200, most = 25000 } = {}) { const end = Date.now() + most; let since = Date.now(); while (Date.now() < end) { if (net.open() || !loaded()) since = Date.now(); else if (Date.now() - since > quiet) return; await sleep(50); } }
const metrics = async t => Object.fromEntries((await t.send('Performance.getMetrics')).metrics.map(m => [m.name, m.value]));

// The words on the screen, shadow trees included, digits made equal because clocks and counts change.
const WORDS = `(()=>{const out=[];const go=r=>{for(const e of r.childNodes){if(e.nodeType===3){if(!e.data.trim()||e.parentElement&&/^(SCRIPT|STYLE|NOSCRIPT)$/.test(e.parentElement.tagName))continue;const q=document.createRange();q.selectNodeContents(e);const b=q.getBoundingClientRect();if(b.width<1||b.bottom<0||b.top>innerHeight||b.right<0||b.left>innerWidth)continue;const p=e.parentElement;if(p&&!p.checkVisibility({opacityProperty:true,visibilityProperty:true}))continue;out.push(...e.data.replace(/\\d/g,'0').split(/\\s+/).filter(Boolean))}else if(e.nodeType===1){if(e.shadowRoot)go(e.shadowRoot);go(e)}}};go(document.body);return out})()`;
const alike = (a, b) => { const n = new Map(); for (const w of a) n.set(w, (n.get(w) || 0) + 1); let both = 0; for (const w of b) { const k = n.get(w); if (k) { n.set(w, k - 1); both++; } } return both / Math.max(1, a.length + b.length - both); };
// One visit: opens the page, does the task, says whether it went well.
export async function visit(b, name, { live = false, scripts = true, probe = false, cover = false, time = false, without = '', shot = '', task = true, like = null } = {}) {
  const site = sites[name], t = await tab(b, { scripts }), log = live ? [] : JSON.parse(fs.readFileSync(file(REC, name + '.json'))), misses = []; const res = { name };
  try {
    const net = live ? await record(t, log) : await replay(t, log, misses);
    let loaded = false; t.on('Page.loadEventFired', () => { loaded = true; });
    const parsed = new Map(); if (cover) { t.on('Debugger.scriptParsed', p => parsed.set(p.scriptId, p)); await t.send('Debugger.enable', { maxScriptsCacheSize: 5e8 }); await t.send('Debugger.setSkipAllPauses', { skip: true }); await t.send('Profiler.enable'); await t.send('Profiler.startPreciseCoverage', { callCount: true, detailed: true }); }
    if (time) { await t.send('Performance.setTimeDomain', { timeDomain: 'threadTicks' }); await t.send('Performance.enable'); }
    if (without) await t.send('Page.addScriptToEvaluateOnNewDocument', { source: without });
    if (probe) await t.send('Page.addScriptToEvaluateOnNewDocument', { source: PROBE });
    await t.send('Page.navigate', { url: site.url });
    await settle(net, () => loaded);
    if (time) res.load = await metrics(t);
    if (probe) res.atLoad = await t.eval('window.__probe', { user: false });
    const h = hands(t); res.before = null;
    if (shot && !live) await picture(t, `${name}.${shot}.load.png`);
    if (task && site.task) { try { await site.task(h); await h.until(site.done, without ? 6000 : 12000); if (like) { const end = Date.now() + 5000; for (;;) { res.same = alike(like, await t.look(WORDS)); if (res.same >= 0.9) break; if (Date.now() > end) throw new Error('the screen shows other text: ' + res.same.toFixed(2)); await sleep(250); } } res.ok = true; } catch (e) { res.ok = false; res.why = String(e.message).slice(0, 300); } await settle(net, () => true, { quiet: 600, most: 8000 }); }
    if (time) res.end = await metrics(t);
    res.words = await t.look(WORDS).catch(() => []);
    if (probe) { res.atEnd = await t.eval('window.__probe', { user: false });
      res.dom = await t.eval(`({nodes:document.querySelectorAll('*').length,iframes:[...document.querySelectorAll('iframe')].map(f=>f.src.slice(0,100)),inline:[...document.querySelectorAll('*')].reduce((n,e)=>n+[...e.attributes].filter(a=>a.name.startsWith('on')).length,0),modules:document.querySelectorAll('script[type=module]').length,custom:[...new Set([...document.querySelectorAll('*')].map(e=>e.localName).filter(n=>n.includes('-')))].slice(0,40)})`, { user: false }); }
    if (shot) { res.text = (await t.eval('document.body?document.body.innerText.slice(0,1500):""', { user: false }).catch(() => '')); }
    if (cover) { const { result } = await t.send('Profiler.takePreciseCoverage'); const keep = []; for (const s of result) { const p = parsed.get(s.scriptId); if (!p || p.executionContextAuxData && p.executionContextAuxData.isDefault === false) continue; let src; try { src = (await t.send('Debugger.getScriptSource', { scriptId: s.scriptId })).scriptSource; } catch { continue; } if (/window, '__probe'/.test(src)) continue; keep.push({ url: s.url, id: s.scriptId, module: p.isModule, line: p.startLine, col: p.startColumn, src, stack: !!p.stackTrace, functions: s.functions }); }
      const mine = keep.filter(k => !(k.url === '' && /^\(\(\)=>\{const e=|__probe/.test(k.src))); fs.writeFileSync(file(OUT, name + '.cover.json'), JSON.stringify(mine)); }
    if (live) { await net.done(); fs.writeFileSync(file(REC, name + '.json'), JSON.stringify(log)); res.requests = log.length; }
    if (shot) await picture(t, `${name}.${shot}.end.png`);
    res.errors = [...new Set(t.errors)].slice(0, 8); res.errorCount = t.errors.length; res.misses = [...new Set(misses)].slice(0, 12); res.dialogs = t.dialogs;
  } catch (e) { res.broken = String(e.message).slice(0, 300); }
  await t.close(); return res;
}
if (process.argv[1]?.endsWith('run.mjs')) {
  const [, , cmd, ...list] = process.argv; const all = list.length ? list : Object.keys(sites); const live = cmd === 'record';
  for (const n of all) { const b = await start({ offline: !live }); if (live) await sleep(1000); const r = await visit(b, n, { record: { live, shot: 'live', without: process.env.WITHOUT || '' }, off: { scripts: false, shot: 'off' }, replay: { shot: 'replay' }, probe: { probe: true, cover: false }, cover: { cover: true }, time: { time: true } }[cmd]);
    if (cmd === 'probe') fs.writeFileSync(file(OUT, n + '.probe.json'), JSON.stringify(r)); const { atLoad, atEnd, load, end, text, ...s } = r; fs.appendFileSync(file(OUT, cmd + '.log'), JSON.stringify(r.text !== undefined || cmd === 'time' ? r : s) + '\n'); console.log(JSON.stringify({ ...s, text: (text || '').replace(/\s+/g, ' ').slice(0, 260) })); await b.close(); }
  process.exit(0);
}
