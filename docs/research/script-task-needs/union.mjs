// node union.mjs need|bare: all groups that the eight tasks need, with the sites, and as a file for SET= of breaks.mjs.
import fs from 'node:fs'; const k = process.argv[2] || 'need', u = {}, L = ['hn', 'crontab', 'govuk', 'rustbook', 'goplay', 'wikisort', 'crates', 'pydocs'];
for (const n of L) { const r = JSON.parse(fs.readFileSync(`out/${n}.${k}.json`)); for (const g of r.need) (u[g] ||= []).push(n); for (const [v, x] of Object.entries(r.variants)) for (const [g] of x.adds) if (!r.need.includes(g)) (u[g] ||= []).push(`${n} (${v})`); }
fs.writeFileSync(`out/set.${k}.json`, JSON.stringify(Object.keys(u))); for (const [g, s] of Object.entries(u)) console.log(g, '|', s.join(', ')); console.log(k, Object.keys(u).length);
