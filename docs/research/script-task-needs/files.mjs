// node files.mjs NAME PART...: does the task still go well when the script files whose address holds PART do not parse? (bare and strict)
import fs from 'node:fs'; import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { refuse } from './breaks.mjs';
const [, , n, ...parts] = process.argv, b = await start({ offline: true }), full = await visit(b, n), out = {};
for (const p of parts) { const patch = refuse({ file: u => u.includes(p) }), bare = await visit(b, n, { patch }), strict = await visit(b, n, { patch, like: full.words }); out[p] = { bare: bare.ok || bare.failed, strict: strict.ok || strict.failed, why: strict.why, errors: bare.errors.slice(0, 3) }; console.log(n, p, JSON.stringify(out[p])); }
fs.writeFileSync(`out/${n}.files.json`, JSON.stringify(out, null, 1)); await b.close(); process.exit(0);
