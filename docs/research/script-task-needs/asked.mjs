// node asked.mjs NAME "group"...: one look each with that group missing ("-" for none, "files", "inline"): what was asked for and where the page ended.
import { start } from './cdp.mjs'; import { visit } from './chain.mjs'; import { without } from './without.mjs'; import { refuse } from './breaks.mjs';
const [n, ...gs] = process.argv.slice(2), b = await start({ offline: true });
for (const g of gs) { const how = g === '-' ? {} : g === 'files' ? { patch: refuse({ file: () => true }) } : g === 'inline' ? { patch: refuse({ inline: true, handlers: true }) } : { without: without([g]) }; const v = await visit(b, n, { all: true, judge: false, ...how, shot: 'asked' + gs.indexOf(g) }); console.log(g, '| ok', v.ok, v.failed || '', '| done', v.done.join('; '), '\n   ', JSON.stringify(v.requests), '\n   ', v.misses.join(' ; ').slice(0, 400), v.errors.join(' ; ').slice(0, 300)); }
await b.close(); process.exit(0);
