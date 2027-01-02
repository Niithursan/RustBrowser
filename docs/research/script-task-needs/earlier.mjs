// The tasks of the reading list (issue #182) and the form list (issue #365) that an agent may do: signed out, and
// nothing that a robots.txt closes. Every step can also be done with scripts off.
const q = s => `document.querySelector(${JSON.stringify(s)})`, all = s => `[...document.querySelectorAll(${JSON.stringify(s)})]`, text = `document.body.innerText`;
const shown = e => `(()=>{const e=${e};return !!e&&e.getBoundingClientRect().height>0&&e.checkVisibility({visibilityProperty:true,opacityProperty:true})})()`;
const link = (sel, re) => `js:${all(sel)}.find(e=>${re}.test(e.innerText)&&e.getBoundingClientRect().width>0)`;
const inView = e => `(()=>{const e=${e};if(!e)return false;const r=e.getBoundingClientRect();return r.top>-60&&r.top<innerHeight*0.6})()`;
const cont = h => h.click(link('main button', '/^Continue/'));
const answer = (v, done) => ({ n: 'answer ' + v, page: true, do: async h => { await h.click(`js:${q(`input[type=radio][value="${v}"]`)}.labels[0]`); await cont(h); }, done });
const person = `js:${all('button')}.find(e=>/^Person/.test(e.innerText.trim())&&e.getBoundingClientRect().width>0)`;
const tick = async h => { const box = q('input[name="people[]"]'); if (!await h.look(shown(box + '.labels[0]'))) { await h.click(person); await h.sleep(300); } await h.click(`js:${box}.labels[0]`); await h.sleep(1500); if (!await h.look(`/people/.test(location.search)`)) await h.click(link('button', '/^(Filter results|Apply)/')); };
export const sites = {
  wikiread: { url: 'https://en.wikipedia.org/wiki/Main_Page', steps: [
    { n: 'open an article', page: true, do: h => h.click('#mp-tfa p b a'), done: `!/Main_Page/.test(location.pathname)&&${shown(q('#mw-content-text p'))}&&${text}.length>3000` } ] },
  wikiarticle: { url: 'https://en.wikipedia.org/wiki/Web_browser', steps: [
    { n: 'jump to a section', do: h => h.click(`js:${all('a[href="#History"]')}.find(e=>e.getBoundingClientRect().width>0)`), done: `location.hash==='#History'&&${inView(q('#History'))}` },
    { n: 'see the infobox', do: h => h.key('Home'), done: shown(q('.infobox')) },
    { n: 'follow a link', page: true, do: h => h.click('#mw-content-text p a[href="/wiki/World_Wide_Web"]'), done: `/World_Wide_Web/.test(location.pathname)&&${shown(q('#mw-content-text p'))}` },
    { n: 'go back', page: true, do: h => h.back(), done: `/Web_browser/.test(location.pathname)&&${shown(q('#mw-content-text p'))}` } ] },
  wikijapan: { url: 'https://en.wikipedia.org/wiki/Japan', steps: [
    { n: 'read to the end', do: async h => { const high = await h.look('document.documentElement.scrollHeight'); for (let y = 0; y < high; y += 800) { await h.look(`window.scrollTo({top:${y},behavior:'instant'})`); await h.sleep(60); } }, done: `${all('#mw-content-text p')}.filter(e=>e.innerText.length>80&&!e.getBoundingClientRect().height).length===0&&${all('#mw-content-text img')}.filter(e=>e.getBoundingClientRect().width>100&&e.complete&&e.naturalWidth).length>10` } ] },
  wikisearch: { url: 'https://en.wikipedia.org/wiki/Web_browser', rec: 'wikisearch', steps: [
    { n: 'search for a title', do: async h => { await h.click(`js:${all('input[name=search]')}.find(e=>e.getBoundingClientRect().width>50)`); await h.sleep(1200); await h.type('Firefox', 120); await h.sleep(800); await h.key('Enter'); }, done: /GET Document https:\/\/en\.wikipedia\.org\/(w\/index\.php|wiki\/Special:Search)\?.*search=Firefox/ } ] },
  hnread: { url: 'https://news.ycombinator.com/', slow: 31000, steps: [
    { n: 'open the comments', page: true, do: h => h.click(`js:${all('.subtext a, .subline a')}.find(e=>/\\d+.comments/.test(e.innerText))`), done: `/item/.test(location.pathname)&&${all('.commtext')}.length>3&&${shown(q('.commtext'))}` },
    { n: 'go back', page: true, do: h => h.back(), done: `location.pathname==='/'&&${all('tr.athing')}.length>=20` },
    { n: 'next page', page: true, do: h => h.click('a.morelink'), done: `/p=2/.test(location.search)&&${all('tr.athing')}.length>=20` } ] },
  govread: { url: 'https://www.gov.uk/vat-rates', steps: [
    { n: 'see the table', do: h => h.sleep(50), done: `${shown(q('table'))}&&/20%/.test(${q('table')}.innerText)` },
    { n: 'follow a link', page: true, do: h => h.click('main a[href$="/vat-rates-on-different-goods-and-services"], main a[href*="rates-of-vat-on-different-goods"]'), done: `/different-goods/.test(location.pathname)&&${shown(q('main table, main .govspeak'))}` },
    { n: 'go back', page: true, do: h => h.back(), done: `/^\\/vat-rates/.test(location.pathname)&&${shown(q('table'))}` } ] },
  govtax: { url: 'https://www.gov.uk/income-tax-rates', steps: [
    { n: 'see the table', do: h => h.sleep(50), done: `${shown(q('table'))}&&/Basic rate/.test(${text})` },
    { n: 'next part', page: true, do: h => h.click('main nav a[href^="/income-tax-rates/"]'), done: `/income-tax-rates\\/./.test(location.pathname)&&${shown(q('main h1'))}` } ] },
  govcalc: { url: 'https://www.gov.uk/calculate-your-holiday-entitlement/y', steps: [
    answer('regular', `/\\/y\\/regular$/.test(location.pathname)`), answer('days-worked-per-week', `/days-worked-per-week$/.test(location.pathname)`),
    { n: 'go back one question', page: true, do: h => h.back(), done: `/\\/y\\/regular$/.test(location.pathname)&&${shown(q('input[value=days-worked-per-week]') + '.labels[0]')}` },
    { ...answer('days-worked-per-week', `/days-worked-per-week$/.test(location.pathname)`), n: 'answer again' }, answer('full-year', `/full-year$/.test(location.pathname)`),
    { n: 'type a number', page: true, do: async h => { await h.click('input[name=response]'); await h.type('5'); await cont(h); }, done: `/28 days/.test(${text})` } ] },
  govnews: { url: 'https://www.gov.uk/search/news-and-communications', steps: [
    { n: 'filter by a word', page: true, do: async h => { await h.click('#finder-keyword-search'); await h.type('budget'); await h.key('Enter'); }, done: `/keywords=budget/.test(location.search)&&/budget/i.test((${q('#js-results, .finder-results')}||{}).innerText||'')` },
    { n: 'tick a box', page: true, do: tick, done: `/people/.test(location.search)&&/keywords=budget/.test(location.search)&&${q('input[name="people[]"]')}.checked` } ] },
  rustblog: { url: 'https://blog.rust-lang.org/', steps: [
    { n: 'open a post', page: true, do: h => h.click('a[href*="Rust-1.100.0"]'), done: `/Rust-1/.test(location.pathname)&&${shown(q('pre'))}&&${text}.length>1500` } ] },
  danluu: { url: 'https://danluu.com/', steps: [
    { n: 'open a post', page: true, do: h => h.click('a[href*="slow-device"]'), done: `/slow-device/.test(location.pathname)&&${shown(q('table'))}` },
    { n: 'follow a footnote', do: h => h.click('a[href^="#fn:"]'), done: `/^#fn:/.test(location.hash)&&${inView('document.getElementById(decodeURIComponent(location.hash.slice(1)))')}||/^#fn:/.test(location.hash)&&scrollY+innerHeight>document.documentElement.scrollHeight-5` },
    { n: 'and back', do: h => h.click(`js:${q('a[href^="#fnref:"]')}`), done: `/^#fnref:/.test(location.hash)` } ] },
  ddg: { url: 'https://html.duckduckgo.com/html/', slow: 2000, steps: [
    { n: 'search', page: true, do: async h => { await h.click('input[name=q]'); await h.type('sqlite'); await h.key('Enter'); }, done: `${all('.result__a')}.length>5` },
    { n: 'second page', page: true, do: h => h.click('.nav-link input[value=Next]'), done: `${all('.result__a')}.length>5&&${all('.nav-link input[value=Previous]')}.length>0` },
    { n: 'go back', page: true, do: h => h.back(), done: `${all('.result__a')}.length>5&&${all('.nav-link input[value=Previous]')}.length===0` },
    { n: 'change the region', page: true, do: async h => { await h.click('select[name=kl]'); await h.type('Ger'); await h.key('Enter'); await h.sleep(800); if (!h.asked.some(a => /kl=de-de/.test(a.post || ''))) await h.click('input[type=submit]'); }, done: `${all('.result__a')}.length>5&&${q('select[name=kl]')}.value==='de-de'` } ] },
  debian: { url: 'https://packages.debian.org/index', steps: [
    { n: 'fill in and reset', do: async h => { await h.click('#kw'); await h.type('abc'); await h.click('#src'); await h.click('input[name=exact]'); await h.click('form input[type=reset]'); }, done: `${q('#kw')}.value===''&&${q('#onlynames')}.checked&&!${q('input[name=exact]')}.checked` },
    { n: 'search', page: true, do: async h => { await h.click('#kw'); await h.type('unrar'); await h.click('input[name=exact]'); await h.click('select[name=section]'); await h.type('non-free', 20); await h.key('Enter'); await h.sleep(200); await h.click('form input[type=submit]'); }, done: `/keywords=unrar/.test(location.search)&&/exact=1/.test(location.search)&&/section=non-free/.test(location.search)&&/Package unrar/.test(${text})` } ] },
  archforum: { url: 'https://bbs.archlinux.org/index.php', slow: 2000, steps: [
    { n: 'open a forum', page: true, do: h => h.click('#brdmain .tclcon h3 a'), done: `/viewforum/.test(location.pathname)&&${all('#brdmain table tr')}.length>5` },
    { n: 'jump with the list', page: true, do: async h => { await h.click('#qjump select'); await h.key('ArrowDown'); await h.key('ArrowDown'); await h.key('Enter'); await h.sleep(1200); if (!await h.look(`/id=/.test(location.search)&&${q('#qjump select')}.selectedIndex>1`)) await h.click('#qjump input[type=submit]'); }, done: `/viewforum/.test(location.pathname)&&${q('#qjump select')}.selectedIndex>1` } ] },
  archlogin: { url: 'https://bbs.archlinux.org/login.php', steps: [
    { n: 'send it empty', do: h => h.click('#login input[type=submit]'), done: 'true' } ] },
};
