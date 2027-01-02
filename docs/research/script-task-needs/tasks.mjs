import { sites as earlier, shown } from './earlier.mjs';
// The tasks of the script list (issue #374) as chains of steps. `do` is the way with the mouse, `keys` the one
// with the keyboard alone; `done` is what can be seen when the step went well, and is false before it.
const q = s => `document.querySelector(${JSON.stringify(s)})`, all = s => `[...document.querySelectorAll(${JSON.stringify(s)})]`;
const byText = (sel, t) => `js:${all(sel)}.find(e=>e.innerText.trim().startsWith(${JSON.stringify(t)})&&e.getBoundingClientRect().width>0)`;
// The cookie question of GOV.UK, if it is there: no optional cookies.
const REJECT = byText('button', 'Reject additional');
const typed = (before, text) => async h => { await before(h); await h.type(text); };
const shownRows = `${all('tr.athing.comtr')}.filter(e=>e.getBoundingClientRect().height>0).length`;
const firstPlace = `(${q('table.sortable tbody tr:nth-child(2) td:nth-child(2)')}||{}).innerText`, places = `${all('table.sortable tbody tr')}.slice(1,200).map(r=>(r.cells[0]||{}).innerText||'').map(x=>x.replace(/\\u00a0/g,' ').trim()).filter(Boolean)`;
const sorted = sign => `(()=>{const l=${places}.filter(x=>/^[A-Z]/.test(x));let good=0;for(let i=1;i<l.length;i++)if(${sign}*l[i-1].localeCompare(l[i])<=0)good++;return l.length>50&&good/(l.length-1)>0.9})()`;
const program = s => `package main\n\nimport "fmt"\n\nfunc main() {\n${s}\n}\n`, out = `(${q('#output, .js-playgroundOutputEl, .Playground-output')}||document.body).innerText`;
const write = text => async h => { await h.click('textarea#code'); await h.key('a', 2); await h.type(program(text), 15); await h.click('#run'); };
const writeKeys = text => async h => { await h.tabTo('textarea#code'); await h.key('a', 2); await h.type(program(text), 15); await h.key('Enter', 8); };
const reloaded = x => `performance.getEntriesByType('navigation')[0].type==='reload'&&document.readyState==='complete'&&(${x})`;
export const sites = {
  ...earlier,
  hn: { slow: 31000, url: 'https://news.ycombinator.com/item?id=50990663', steps: [
    { n: 'collapse', do: async h => { await h.click('a.togg'); }, keys: async h => { await h.tabTo('a.togg'); await h.key('Enter'); }, done: `/more/.test(${q('a.togg')}.innerText)&&${all('tr.noshow,tr.coll')}.length>0` },
    { n: 'open again', do: async h => { await h.click('a.togg'); }, keys: async h => { await h.tabTo('a.togg'); await h.key('Enter'); }, done: `!/more/.test(${q('a.togg')}.innerText)&&${q('a.togg')}.closest('tr.comtr').nextElementSibling.getBoundingClientRect().height>0` },
    { n: 'reload', page: true, do: h => h.reload(), done: `performance.getEntriesByType('navigation')[0].type==='reload'&&!!${q('a.togg')}` } ] },
  crontab: { url: 'https://crontab.guru/', steps: [
    { n: 'type a right one', do: async h => { await h.click('#input'); await h.key('a', 2); await h.type('*/5 9 * * 1'); }, keys: async h => { await h.tabTo('#input'); await h.key('a', 2); await h.type('*/5 9 * * 1'); }, done: `/every 5th minute past hour 9 on Monday/i.test(document.body.innerText)` },
    { n: 'type a wrong one', do: async h => { await h.click('#input'); await h.key('a', 2); await h.type('99 9 * * 1'); }, keys: async h => { await h.key('a', 2); await h.type('99 9 * * 1'); }, done: `!/past hour 9 on Monday/i.test(document.body.innerText)&&getComputedStyle(${q('#input')}).borderColor!==${JSON.stringify('x')}&&${q('#input')}.classList.contains('invalid')` },
    { n: 'reload', page: true, do: h => h.reload(), done: reloaded(`/99 9/.test(${q('#input')}.value)&&${q('#input')}.classList.contains('invalid')`) } ] },
  govuk: { url: 'https://www.gov.uk/', steps: [
    { n: 'see suggestions', do: async h => { if (await h.look(`!!${REJECT.slice(3)}`)) await h.click(REJECT); await h.click(`js:${all('input[type=search]')}.find(e=>e.getBoundingClientRect().width>100)`); await h.type('passport', 90); }, keys: async h => { if (await h.look(`!!${REJECT.slice(3)}`)) { await h.tabTo(REJECT); await h.key('Enter'); } await h.tabTo(`js:${all('input[type=search]')}.find(e=>e.getBoundingClientRect().width>100)`); await h.type('passport', 90); }, done: `${all('[role=listbox] [role=option]')}.length>2` },
    { n: 'choose with the arrow keys', do: async h => { await h.key('ArrowDown'); }, done: `${all('[role=option][aria-selected=true]')}.length===1` },
    { n: 'send the search', do: async h => { await h.key('Enter'); }, done: /GET Document https:\/\/www\.gov\.uk\/search\/all\?.*keywords=\w+(\+|%20)\w+/ },
    { n: 'reload', page: true, do: h => h.reload(), done: reloaded(`!!${q('input[type=search]')}`) } ] },
  rustbook: { url: 'https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html', steps: [
    { n: 'search', do: async h => { await h.click('#mdbook-search-toggle'); await h.sleep(300); await h.type('borrow checker', 90); }, keys: async h => { await h.key('s'); await h.sleep(300); await h.type('borrow checker', 90); }, done: `/\\d+ search results? for/.test(document.body.innerText)` },
    { n: 'open a result', do: async h => { await h.click('#mdbook-searchresults a'); }, keys: async h => { await h.key('ArrowDown'); await h.key('Enter'); }, done: `/highlight=/.test(location.search)&&${shown(q('main h1, main h2'))}` },
    { n: 'reload', page: true, do: h => h.reload(), done: `performance.getEntriesByType('navigation')[0].type==='reload'&&${shown(q('main h1, main h2'))}` } ] },
  goplay: { url: 'https://go.dev/play/', steps: [
    { n: 'run', do: async h => { await h.click('#run'); }, keys: async h => { await h.tabTo('#run'); await h.key('Enter'); }, done: `/Program exited/.test(${out})` },
    { n: 'change and run', do: write('fmt.Println("changed it")'), keys: async h => { await h.key('Tab', 8, 30); await writeKeys('fmt.Println("changed it")')(h); }, done: `/^changed it/m.test(${out})&&/Program exited/.test(${out})` },
    { n: 'make a mistake', do: write('fmt.Printn("changed it")'), keys: async h => { await writeKeys('fmt.Printn("changed it")')(h); }, done: `/undefined: fmt\\.Printn/.test(${out})` },
    { n: 'reload', page: true, do: h => h.reload(), done: reloaded(`/package main/.test(${q('textarea#code')}.value)`) } ] },
  wikisort: { also: ['wikisearch', 'wikiread', 'wikijapan', 'wikiarticle'], url: 'https://en.wikipedia.org/wiki/List_of_countries_and_dependencies_by_population', steps: [
    // At 150% Wikipedia asks for larger pictures, which no recording has. They fail as they come into view and the page moves under the
    // pointer, so this way goes to the table first and presses once it lies still.
    { n: 'sort', zoom: async h => { await h.look(`(${all('table.sortable th')}.find(e=>/Location/.test(e.innerText)).scrollIntoView({block:'center'}),1)`); await h.sleep(900); await h.click(`js:${all('table.sortable th')}.find(e=>/Location/.test(e.innerText))`); }, do: async h => { await h.click(`js:${all('table.sortable th')}.find(e=>/Location/.test(e.innerText))`); }, keys: async h => { await h.tabTo(`js:${all('table.sortable th')}.find(e=>/Location/.test(e.innerText))`, 700); await h.key('Enter'); }, done: `!!${q('table.sortable th.headerSortUp, table.sortable th.headerSortDown')}&&${sorted(1)}` },
    { n: 'sort the other way', do: async h => { await h.click(`js:${all('table.sortable th')}.find(e=>/Location/.test(e.innerText))`); }, keys: h => h.key('Enter'), done: sorted(-1) },
    { n: 'reload', page: true, do: h => h.reload(), done: reloaded(`${all('table.sortable th.headerSort')}.length>3&&!${q('th.headerSortDown')}`) } ] },
  crates: { url: 'https://crates.io/', steps: [
    { n: 'search', do: async h => { await h.click('input[name=q]'); await h.type('serde'); await h.key('Enter'); }, keys: async h => { await h.key('s'); await h.sleep(200); await h.type('serde'); await h.key('Enter'); }, done: `/\\/search/.test(location.pathname)&&/serde_json/.test(document.body.innerText)` },
    { n: 'open a package', do: async h => { await h.click('main a[href="/crates/serde"]'); }, keys: async h => { await h.tabTo('main a[href="/crates/serde"]'); await h.key('Enter'); }, done: `location.pathname==='/crates/serde'&&/cargo add serde/.test(document.body.innerText)` },
    { n: 'go back', do: h => h.back(), done: `/\\/search/.test(location.pathname)&&/serde_json/.test(document.body.innerText)` },
    { n: 'reload', page: true, do: h => h.reload(), done: `performance.getEntriesByType('navigation')[0].type==='reload'&&/serde_json/.test(document.body.innerText)` } ] },
  pydocs: { url: 'https://docs.python.org/3/search.html', steps: [
    { n: 'search', do: async h => { await h.click('#search-documentation input[name=q], form input[name=q]'); await h.type('asyncio'); await h.key('Enter'); }, keys: async h => { await h.tabTo('#search-documentation input[name=q], form input[name=q]'); await h.type('asyncio'); await h.key('Enter'); }, done: `/Search finished|found \\d+ page/i.test(document.body.innerText)&&${all('#search-results li')}.length>3` },
    { n: 'open a result', do: async h => { await h.click('#search-results li a'); }, keys: async h => { await h.tabTo('#search-results li a'); await h.key('Enter'); }, done: `!/search\\.html/.test(location.pathname)&&!!${q('h1')}&&/asyncio/i.test(document.body.innerText)` },
    { n: 'go back', do: h => h.back(), done: `/search\\.html/.test(location.pathname)&&/Search finished|found \\d+ page/i.test(document.body.innerText)&&${all('#search-results li')}.length>3` },
    { n: 'reload', page: true, do: h => h.reload(), done: reloaded(`/Search finished|found \\d+ page/i.test(document.body.innerText)&&${all('#search-results li')}.length>3`) } ] },
};
// crates.io shows snow from 1 December 2026 to 10 January 2027, by the clock of the computer. The same recording without it:
sites.crateslater = { ...sites.crates, rec: 'crates', starts: 'crates', patch: (e, body, type) => type === 'Script' && /\/nodes\/0\./.test(e.url) ? Buffer.from(body.toString('utf8').replace('2027-01-11T', '2020-01-11T')) : body };
