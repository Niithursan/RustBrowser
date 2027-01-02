// Turns saved pages into the form that capture.mjs writes.
import fs from 'node:fs'; import zlib from 'node:zlib';
const P = process.env.SAVED_PAGES + '/';
for (const n of process.argv.slice(2)) { const p = JSON.parse(fs.readFileSync(P + n + '/page.json')); const d = 'rec/' + n; fs.mkdirSync(d, { recursive: true }); const log = [];
  for (const f of p.files) { const h = k => f.headers.find(x => x[0].toLowerCase() === k)?.[1]; let b = fs.readFileSync(P + n + '/files/' + f.file); if (/gzip/.test(h('content-encoding') || '') && b[0] === 0x1f) b = zlib.gunzipSync(b); const name = f.file.replace(/\W/g, '_'); fs.writeFileSync(d + '/' + name, b); log.push({ url: f.moved_to || f.address, method: 'GET', status: f.status, ct: h('content-type'), mime: (h('content-type') || '').split(';')[0], size: b.length, file: name }); if (f.moved_to) log.push({ url: f.address, method: 'GET', status: 302, to: f.moved_to }); }
  fs.copyFileSync(d + '/' + p.files[0].file.replace(/\W/g, '_'), d + '/' + n + '.html');
  fs.writeFileSync(d + '/index.json', JSON.stringify({ name: n, scripts: false, snaps: [{ name: n, url: p.files[0].moved_to || p.address }], log })); console.log(n, log.length); }
