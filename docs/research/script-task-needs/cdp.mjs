import { spawn, execFileSync } from 'node:child_process'; import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
export const sleep = ms => new Promise(r => setTimeout(r, ms));
const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
export async function start({ offline = false, jitless = false, bfcache = false } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-measure-'));
  const args = ['--headless=new', '--remote-debugging-pipe', `--user-data-dir=${dir}`, '--no-first-run', '--no-default-browser-check', '--disable-background-networking', '--disable-component-update', '--disable-sync', '--disable-extensions', '--mute-audio', '--disable-features=msImplicitSignin,Translate,msSmartScreenProtection' + (bfcache ? '' : ',BackForwardCache'), 'about:blank'];
  if (offline) args.unshift('--host-resolver-rules=MAP * ~NOTFOUND');
  if (jitless) args.unshift('--js-flags=--jitless');
  const proc = spawn(EDGE, args, { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] });
  const wait = new Map(), on = new Set(); let id = 0, parts = [];
  const got = text => { const m = JSON.parse(text); if (m.id) { const w = wait.get(m.id); wait.delete(m.id); if (!w) return; m.error ? w.bad(new Error(w.method + ': ' + m.error.message)) : w.ok(m.result); } else for (const h of on) h(m); };
  proc.stdio[4].on('data', d => { let i; while ((i = d.indexOf(0)) >= 0) { parts.push(d.subarray(0, i)); const all = Buffer.concat(parts).toString('utf8'); parts = []; d = d.subarray(i + 1); got(all); } if (d.length) parts.push(d); });
  for (const q of [proc.stdio[3], proc.stdio[4]]) q.on('error', () => {});
  const send = (method, params = {}, sessionId) => new Promise((ok, bad) => { const n = ++id; const clock = setTimeout(() => { if (wait.delete(n)) bad(new Error(method + ' took too long')); }, 45000); wait.set(n, { ok: v => { clearTimeout(clock); ok(v); }, bad: e => { clearTimeout(clock); bad(e); }, method }); proc.stdio[3].write(JSON.stringify({ id: n, method, params, sessionId }) + '\0'); });
  return { send, on, pid: proc.pid, version: await send('Browser.getVersion'), async close() { await Promise.race([send('Browser.close').catch(() => {}), sleep(3000)]); await sleep(800); if (proc.exitCode === null) try { execFileSync('taskkill', ['/PID', String(proc.pid), '/T', '/F'], { stdio: 'ignore' }); } catch {} for (let i = 0; i < 5; i++) { try { fs.rmSync(dir, { recursive: true, force: true }); break; } catch { await sleep(1000); } } } };
}
// A tab in a context of its own: no cookies, cache or storage from anywhere else.
export async function tab(b, { scripts = true, zoom = 1 } = {}) {
  const { browserContextId } = await b.send('Target.createBrowserContext');
  const { targetId } = await b.send('Target.createTarget', { url: 'about:blank', browserContextId });
  const { sessionId } = await b.send('Target.attachToTarget', { targetId, flatten: true });
  const hs = [];
  const t = { send: (m, p) => b.send(m, p, sessionId), on(name, f) { const h = m => m.sessionId === sessionId && m.method === name && f(m.params); b.on.add(h); hs.push(h); },
    async eval(x, { user = true } = {}) { const r = await t.send('Runtime.evaluate', { expression: x, awaitPromise: true, returnByValue: true, userGesture: user }); if (r.exceptionDetails) throw new Error('page: ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.text)); return r.result.value; },
    // In a script world of its own, so that looking is not counted as the page's doing.
    async look(x) { const { executionContextId: contextId } = await t.send('Page.createIsolatedWorld', { frameId: targetId, worldName: 'look' }); const r = await t.send('Runtime.evaluate', { expression: x, contextId, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error('look: ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.text)); return r.result.value; },
    async close() { hs.forEach(h => b.on.delete(h)); await b.send('Target.disposeBrowserContext', { browserContextId }).catch(() => {}); } };
  for (const d of ['Page', 'Runtime']) await t.send(d + '.enable');
  await t.send('Emulation.setDeviceMetricsOverride', { width: Math.round(1280 / zoom), height: Math.round(900 / zoom), deviceScaleFactor: zoom, mobile: false });
  await t.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  if (!scripts) await t.send('Emulation.setScriptExecutionDisabled', { value: true });
  t.errors = []; t.on('Runtime.exceptionThrown', p => t.errors.push((p.exceptionDetails.exception?.description || p.exceptionDetails.text || '').split('\n')[0].slice(0, 200)));
  t.on('Page.javascriptDialogOpening', () => { t.dialogs = (t.dialogs || 0) + 1; t.send('Page.handleJavaScriptDialog', { accept: false }).catch(() => {}); });
  return t;
}
