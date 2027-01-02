// node base.mjs NAME...: replays every chain in its three ways and says what was asked for that no recording has.
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs';
const b = await start({ offline: true });
for (const n of process.argv.slice(2)) for (const variant of (process.env.V ?? ',keys,zoom').split(',')) { const s = Date.now(), r = await visit(b, n, { variant, shot: 'replay' });
  fs.writeFileSync(`out/${n}${variant ? '-' + variant : ''}.replay.json`, JSON.stringify(r)); console.log(n, variant || 'mouse', r.ok, r.done.length, r.failed || '', r.why || r.broken || '', '| misses', r.misses.length, r.misses.filter(m => !/ (Image|Font|Ping|Other) /.test(m)).slice(0, 8).join(' ; '), '| errors', r.errors.slice(0, 3).join(' ; '), '| dialogs', r.dialogs, '|', ((Date.now() - s) / 1000) | 0, 's'); }
await b.close(); process.exit(0);
