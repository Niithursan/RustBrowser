// The harness of script-needs/run.mjs for tasks of several steps and several pages.
//   node chain.mjs record NAME [VARIANT]   opens the live pages once, does the steps, keeps the answers
//   node chain.mjs replay|probe|time|off NAME [VARIANT]   the same from the recording, network cut
import fs from 'node:fs'; import { start, tab, sleep } from './cdp.mjs'; import { sites } from './tasks.mjs'; import { closed } from './robots.mjs';
const PROBE = fs.readFileSync(new URL('./probe.js', import.meta.url), 'utf8');
export const REC = new URL('./rec/', import.meta.url), OUT = new URL('./out/', import.meta.url);
export const file = (d, n) => new URL(encodeURIComponent(n), d);

// Live: asks the servers, but nothing that a robots.txt closes, and keeps what they answer.
async function record(t, log, asked, blocked) {
  await t.send('Network.enable', { maxTotalBufferSize: 4e8, maxResourceBufferSize: 1e8 });
  await t.send('Network.setBypassServiceWorker', { bypass: true });
  const reqs = new Map(), jobs = [];
  t.on('Network.requestWillBeSent', p => {
    if (p.redirectResponse) { const r = reqs.get(p.requestId); if (r) log.push({ ...r, status: p.redirectResponse.status, headers: p.redirectResponse.headers, body: '', size: p.redirectResponse.encodedDataLength }); }
    if (/^(data|blob|about|chrome)/.test(p.request.url)) return;
    reqs.set(p.requestId, { url: p.request.url, method: p.request.method, post: p.request.postData, type: p.type });
  });
  t.on('Network.responseReceived', p => { const r = reqs.get(p.requestId); if (r) Object.assign(r, { status: p.response.status, headers: p.response.headers, mime: p.response.mimeType, type: p.type }); });
  t.on('Network.webSocketCreated', p => log.push({ type: 'WebSocket', url: p.url }));
  t.on('Network.loadingFailed', p => { const r = reqs.get(p.requestId); if (r) { log.push({ ...r, status: undefined, failed: p.errorText || p.blockedReason }); reqs.delete(p.requestId); } });
  t.on('Network.loadingFinished', p => { const r = reqs.get(p.requestId); if (!r) return; reqs.delete(p.requestId); r.size = p.encodedDataLength;
    jobs.push(t.send('Network.getResponseBody', { requestId: p.requestId }).then(x => log.push({ ...r, body: x.body, b64: x.base64Encoded }), e => log.push({ ...r, body: '', lost: String(e) }))); });
  await t.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  t.on('Fetch.requestPaused', async p => { const u = p.request.url, requestId = p.requestId; asked.push({ m: p.request.method, u, type: p.resourceType, post: p.request.postData });
    const why = /^(data|blob|chrome)/.test(u) ? '' : /challenge|captcha|anubis|cdn-cgi|makemeaperson/i.test(u) ? 'a check for robots, not opened' : closed(u);
    try { if (!why) await t.send('Fetch.continueRequest', { requestId }); else { blocked.push(why + ': ' + p.request.method + ' ' + u.slice(0, 200)); await (p.resourceType === 'Document' ? t.send('Fetch.fulfillRequest', { requestId, responseCode: 204 }) : t.send('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' })); } } catch {} });
  return { open: () => reqs.size, done: () => Promise.all(jobs) };
}

// Wikipedia asks for its script modules in bundles, and which ones it bundles depends on what is there already. A bundle that
// was not recorded is put together from the modules in the recordings; res.misses names the modules that no recording has.
const START = /(?=mw\.loader\.impl\(function\(\)\{return\[")/;
export const unpack = list => list.split('|').flatMap(g => { const dot = g.lastIndexOf('.', g.includes(',') ? g.indexOf(',') : g.length); if (!g.includes(',')) return [g]; const head = dot < 0 ? '' : g.slice(0, dot + 1); return g.slice(head.length).split(',').map(x => head + x); });
function bundles(log) { const at = new Map(); for (const e of log) if (e.type === 'Script' && e.status === 200 && /load\.php/.test(e.url) && !/only=/.test(e.url)) for (const p of Buffer.from(e.body || '', e.b64 ? 'base64' : 'utf8').toString().split(START)) { const m = /^mw\.loader\.impl\(function\(\)\{return\["([^@"]+)@/.exec(p); if (m) at.set(m[1], p); } return at; }

// From the recording. A page that is not in it is answered with 204, so the page that asked stays.
const bare = u => u.split(/[?#]/)[0];
export async function replay(t, log, misses, asked, patch, stand) {
  const all = log.filter(e => e.status && e.method && !e.lost), at = new Map(), modules = all.some(e => /load\.php/.test(e.url)) ? bundles(all) : null; let open = 0;
  const bundle = u => { if (!modules || !/load\.php\?/.test(u) || /[?&]only=/.test(u)) return null; const want = unpack(new URL(u).searchParams.get('modules') || ''), no = want.filter(m => !modules.has(m)); if (no.length) misses.push('modules ' + no.join()); return { type: 'Script', url: u, status: 200, headers: { 'content-type': 'text/javascript; charset=utf-8' }, body: want.map(m => modules.get(m) || '').join('') + (no.length ? `mw.loader.state(${JSON.stringify(Object.fromEntries(no.map(m => [m, 'missing'])))});` : '') }; };
  const standIn = (u, type) => { if (type !== 'Document' || !stand?.test.test(u)) return null; const e = all.find(e => e.type === 'Document' && e.url === stand.from), b = Buffer.from(e.body, e.b64 ? 'base64' : 'utf8').toString(); misses.push('stand-in for ' + u); return { ...e, b64: false, body: (stand.fill ? stand.fill(b, new URL(u).searchParams) : b).replace(/<head[^>]*>/i, '$&<meta name="stand-in">') }; };
  const pick = (k, l) => { if (!l.length) return null; const i = at.get(k) || 0; at.set(k, i + 1); return l[Math.min(i, l.length - 1)]; };
  const index = new Map(); for (const e of all) for (const k of [e.method + ' ' + e.url.split('#')[0], e.method + ' ~' + bare(e.url)]) index.has(k) ? index.get(k).push(e) : index.set(k, [e]);
  const find = (m, u, post) => { const k = m + ' ' + u, l = index.get(k) || (/load\.php|\/search|\/crates\/|\.html\?/.test(u) ? [] : index.get(m + ' ~' + bare(u))) || []; if (post) { const same = l.filter(e => e.post === post); if (same.length) return same[0]; } return pick(k, l); };
  await t.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  t.on('Fetch.requestPaused', async p => { open++; const requestId = p.requestId, u = p.request.url.split('#')[0], m = p.request.method; asked.push({ m, u: p.request.url, type: p.resourceType, post: p.request.postData });
    const origin = p.request.headers.Origin || p.request.headers.origin, e = /^(data|blob):/.test(u) ? null : find(m, u, p.request.postData) || (m === 'GET' ? bundle(u) || standIn(u, p.resourceType) : null);
    try {
      if (/^(data|blob):/.test(u)) await t.send('Fetch.continueRequest', { requestId });
      else if (!e && m === 'OPTIONS') await t.send('Fetch.fulfillRequest', { requestId, responseCode: 204, responseHeaders: [['access-control-allow-origin', origin || '*'], ['access-control-allow-credentials', 'true'], ['access-control-allow-methods', 'GET,POST,PUT,PATCH,DELETE'], ['access-control-allow-headers', p.request.headers['Access-Control-Request-Headers'] || '*']].map(([name, value]) => ({ name, value })) });
      else if (!e) { misses.push(m + ' ' + p.resourceType + ' ' + u.slice(0, 200)); await (p.resourceType === 'Document' ? t.send('Fetch.fulfillRequest', { requestId, responseCode: 204 }) : t.send('Fetch.failRequest', { requestId, errorReason: 'ConnectionRefused' })); }
      else { const hs = Object.entries(e.headers || {}).filter(([k]) => !/^(content-encoding|content-length|transfer-encoding|set-cookie|strict-transport-security|alt-svc|clear-site-data|report-to|nel)$/i.test(k)).flatMap(([name, value]) => value.split('\n').map(v => ({ name, value: v })));
        let body = Buffer.from(e.body || '', e.b64 ? 'base64' : 'utf8'); if (patch) body = patch(e, body, p.resourceType) ?? body;
        await t.send('Fetch.fulfillRequest', { requestId, responseCode: e.status, responseHeaders: hs, body: body.toString('base64') }); }
    } catch {} open--; });
  return { open: () => open };
}

export function hands(t, asked) {
  const el = s => s.startsWith('js:') ? s.slice(3) : `document.querySelector(${JSON.stringify(s)})`;
  const at = async s => { const r = await t.look(`(()=>{const e=${el(s)};if(!e)return null;const q=e.getBoundingClientRect();if(q.top<0||q.bottom>innerHeight)e.scrollIntoView({block:'center',behavior:'instant'});const r=e.getClientRects()[0]||e.getBoundingClientRect();return[r.left+r.width/2,r.top+r.height/2,r.width]})()`); if (!r) throw new Error('no element ' + s.slice(0, 100)); if (!r[2]) throw new Error('not shown ' + s.slice(0, 100)); return r; };
  const mouse = (type, x, y, buttons = 0) => t.send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' && !buttons ? 'none' : 'left', buttons, clickCount: type === 'mouseMoved' ? 0 : 1 });
  const KEYS = { Enter: [13, '\r'], ArrowDown: [40], ArrowLeft: [37], ArrowRight: [39], ArrowUp: [38], Escape: [27], Tab: [9], ' ': [32, ' ', 'Space'], End: [35], Home: [36], Backspace: [8] };
  const h = { sleep, look: x => t.look(x), at, asked,
    async click(s) { const [x, y] = await at(s); await h.clickAt(x, y); },
    async clickAt(x, y) { await mouse('mouseMoved', x, y); await mouse('mousePressed', x, y, 1); await mouse('mouseReleased', x, y); await sleep(50); },
    async drag(x1, y1, x2, y2) { await mouse('mouseMoved', x1, y1); await mouse('mousePressed', x1, y1, 1); for (let i = 1; i <= 6; i++) await mouse('mouseMoved', x1 + (x2 - x1) * i / 6, y1 + (y2 - y1) * i / 6, 1); await mouse('mouseReleased', x2, y2); await sleep(50); },
    async type(text, gap = 60) { for (const c of text) { if (c === '\n') { await h.key('Enter'); continue; } const code = c >= 'a' && c <= 'z' ? 'Key' + c.toUpperCase() : c >= '0' && c <= '9' ? 'Digit' + c : undefined, vk = /[a-z0-9 ]/i.test(c) ? c.toUpperCase().charCodeAt(0) : 0; await t.send('Input.dispatchKeyEvent', { type: 'keyDown', text: c, key: c, code, windowsVirtualKeyCode: vk }); await t.send('Input.dispatchKeyEvent', { type: 'keyUp', key: c, code, windowsVirtualKeyCode: vk }); await sleep(gap); } },
    async key(k, modifiers = 0, gap = 40) { const [vk, text, code] = KEYS[k] || [k.toUpperCase().charCodeAt(0)]; const q = { key: k, code: code || (KEYS[k] ? k : 'Key' + k.toUpperCase()), windowsVirtualKeyCode: vk, modifiers, ...(modifiers === 2 && k === 'a' ? { commands: ['selectAll'] } : {}) }; await t.send('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', text, ...q }); await t.send('Input.dispatchKeyEvent', { type: 'keyUp', ...q }); await sleep(gap); },
    // Tab until the element has the keyboard: what somebody without a mouse does.
    async tabTo(s, most = 400) { for (let i = 0; i < most; i++) { if (await t.look(`(()=>{const e=${el(s)};return !!e&&(document.activeElement===e||e.contains(document.activeElement)&&document.activeElement!==document.body)})()`)) return i; await h.key('Tab', 0, 3); } throw new Error('Tab never reached ' + s.slice(0, 100)); },
    async back() { const r = await t.send('Page.getNavigationHistory'); await t.send('Page.navigateToHistoryEntry', { entryId: r.entries[r.currentIndex - 1].id }); await sleep(300); },
    async reload() { await t.send('Page.reload'); await sleep(300); },
    async until(x, ms = 12000) { const end = Date.now() + ms; while (Date.now() < end) { try { if (x instanceof RegExp ? asked.some(a => x.test(a.m + ' ' + a.type + ' ' + a.u + ' ' + (a.post || ''))) : await t.look(x)) return true; } catch {} await sleep(100); } throw new Error('never: ' + String(x).slice(0, 140)); } };
  return h;
}

const picture = (t, n) => Promise.race([t.send('Page.captureScreenshot').then(r => fs.writeFileSync(file(OUT, n), Buffer.from(r.data, 'base64'))), sleep(9000)]).catch(() => {});
async function settle(net, loaded, quiet = 900, most = 20000) { const end = Date.now() + most; let since = Date.now(); while (Date.now() < end) { if (net.open() || !loaded()) since = Date.now(); else if (Date.now() - since > quiet) return; await sleep(40); } }
const metrics = async t => Object.fromEntries((await t.send('Performance.getMetrics')).metrics.map(m => [m.name, m.value]));
// The words on the screen, shadow trees included, digits made equal because clocks and counts change.
export const WORDS = `(()=>{const out=[];const go=r=>{for(const e of r.childNodes){if(e.nodeType===3){if(!e.data.trim()||e.parentElement&&/^(SCRIPT|STYLE|NOSCRIPT)$/.test(e.parentElement.tagName))continue;const q=document.createRange();q.selectNodeContents(e);const b=q.getBoundingClientRect();if(b.width<1||b.bottom<0||b.top>innerHeight||b.right<0||b.left>innerWidth)continue;const p=e.parentElement;if(p&&!p.checkVisibility({opacityProperty:true,visibilityProperty:true}))continue;out.push(...e.data.replace(/\\d/g,'0').split(/\\s+/).filter(Boolean))}else if(e.nodeType===1){if(e.shadowRoot)go(e.shadowRoot);go(e)}}};go(document.body);return out})()`;
// The same for the whole page, wherever it is scrolled to.
export const ALLWORDS = WORDS.replace('b.width<1||b.bottom<0||b.top>innerHeight||b.right<0||b.left>innerWidth', 'b.width<2||b.height<2||b.right+scrollX<0||b.bottom+scrollY<0');
export const alike = (a, b) => { const n = new Map(); for (const w of a) n.set(w, (n.get(w) || 0) + 1); let both = 0; for (const w of b) { const k = n.get(w); if (k) { n.set(w, k - 1); both++; } } return both / Math.max(1, a.length + b.length - both); };

// One visit: opens the page, does step after step, says how far it went. `like` holds the words of the full
// page after each step; then a step also counts as failed when the screen shows other words.
export async function visit(b, name, { live = false, scripts = true, probe = false, time = false, without = '', shot = '', like = null, variant = '', patch = null, upTo = 99, all = false, judge = true } = {}) {
  const site = sites[name], t = await tab(b, { scripts, zoom: variant === 'zoom' ? 1.5 : 1 }), rec = (site.rec || name) + '.json', misses = [], asked = [], blocked = [], documents = [], log = live ? [] : JSON.parse(fs.readFileSync(file(REC, rec)));
  // Files that this way needs and another recording of the site has.
  if (!live) for (const r of site.also || []) log.push(...JSON.parse(fs.readFileSync(file(REC, r + '.json'))).filter(e => /load\.php/.test(e.url || '') && !log.some(x => x.url === e.url)));
  const res = { name, variant, done: [], same: [], words: [], moves: [], times: [] };
  try {
    const net = live ? await record(t, log, asked, blocked) : await replay(t, log, misses, asked, patch || site.patch, site.stand);
    let loaded = false; t.on('Page.loadEventFired', () => { loaded = true; });
    t.on('Page.frameNavigated', p => { if (!p.frame.parentId) res.moves.push(p.type + ' ' + p.frame.url.slice(0, 160)); });
    t.on('Page.navigatedWithinDocument', p => res.moves.push('within ' + (p.navigationType || '') + ' ' + p.url.slice(0, 160)));
    t.on('Page.backForwardCacheNotUsed', p => res.moves.push('no back/forward cache: ' + [...new Set(p.notRestoredExplanations.map(x => x.reason))].join()));
    t.on('Runtime.bindingCalled', p => { if (p.name === '__tell') documents.push(JSON.parse(p.payload)); });
    if (time) { await t.send('Performance.setTimeDomain', { timeDomain: 'threadTicks' }).catch(() => {}); await t.send('Performance.enable'); }
    if (without) await t.send('Page.addScriptToEvaluateOnNewDocument', { source: without });
    if (probe) { await t.send('Runtime.addBinding', { name: '__tell' }); await t.send('Page.addScriptToEvaluateOnNewDocument', { source: PROBE }); }
    await t.send('Page.navigate', { url: site.url }); await settle(net, () => loaded);
    const h = hands(t, asked); if (shot) await picture(t, `${name}${variant}.${shot}.0.png`); if (time) res.times.push({ step: 'open', ...await metrics(t) });
    res.start = await t.look(all ? ALLWORDS : WORDS).catch(() => []); let i = 0;
    for (const s of site.steps.slice(0, upTo)) { i++; const before = asked.length;
      // What a page tells as it goes can be lost with it, so it is asked before every step too. What counts is which members were used, not how often.
      if (probe) { const d = await t.eval('window.__sum()', { user: false }).catch(() => null); if (d) documents.push(JSON.parse(d)); }
      try { if (live && site.slow && s.page) await sleep(site.slow); await (variant && s[variant] || s.do)(h); await h.until(variant && s['done_' + variant] || s.done, without || patch ? 7000 : 12000); await settle(net, () => true, 450, 8000);
        // It has to last: crates.io showed a package for a moment and then an error page.
        { const test = variant && s['done_' + variant] || s.done; if (!live && !(test instanceof RegExp) && !await t.look(test)) throw new Error('it did not last: ' + test.slice(0, 120)); }
        if (like && judge) { const end = Date.now() + 5000; for (;;) { const same = alike(like[i - 1], await t.look(WORDS)); res.same[i - 1] = +same.toFixed(2); if (same >= 0.9) break; if (Date.now() > end) throw new Error('the screen shows other text: ' + same.toFixed(2)); await sleep(250); } }
        res.done.push(s.n); } catch (e) { res.failed = s.n; res.why = String(e.message).slice(0, 220); }
      res.words.push(await t.look(all ? ALLWORDS : WORDS).catch(() => [])); if (time) res.times.push({ step: s.n, ...await metrics(t) }); (res.requests ||= {})[s.n] = asked.slice(before).filter(a => !/^(data|blob)/.test(a.u) && !/^(Image|Font|Stylesheet)$/.test(a.type)).map(a => `${a.m} ${a.type} ${a.u.slice(0, 150)}`);
      if (shot) await picture(t, `${name}${variant}.${shot}.${i}.png`); if (res.failed) break; }
    res.ok = !res.failed;
    if (probe) { documents.push(JSON.parse(await t.eval('window.__sum()', { user: false }))); res.documents = documents; }
    res.dialogs = t.dialogs || 0; res.errors = [...new Set(t.errors)].slice(0, 12); res.misses = [...new Set(misses)]; res.blocked = [...new Set(blocked)]; res.askedHosts = [...new Set(asked.filter(a => /^http/.test(a.u)).map(a => new URL(a.u).host))];
    if (live) { await settle(net, () => true, 1000, 8000); await net.done(); fs.writeFileSync(file(REC, name + (variant ? '-' + variant : '') + '.json'), JSON.stringify(log)); res.recorded = log.length; }
  } catch (e) { res.ok = false; res.broken = String(e.message).slice(0, 300); }
  await t.close(); return res;
}
if (process.argv[1]?.endsWith('chain.mjs')) {
  const [, , cmd, name, variant = ''] = process.argv, live = cmd === 'record' || cmd === 'record-off'; if (live && !['wikiread', 'hnread'].includes(name)) { console.log('no more live visits'); process.exit(1); } const b = await start({ offline: !live, bfcache: process.env.BFCACHE === '1' });
  console.log('browser', b.pid); const r = await visit(b, name, { variant, live, probe: cmd === 'probe', time: cmd === 'time', scripts: !cmd.endsWith('off'), shot: cmd === 'probe' || cmd === 'time' ? '' : (live ? 'live' : cmd) });
  fs.writeFileSync(file(OUT, `${name}${variant ? '-' + variant : ''}.${cmd}.json`), JSON.stringify(r)); const { words, start: s0, documents, times, ...s } = r; console.log(JSON.stringify(s, null, 1)); await b.close(); process.exit(0);
}
