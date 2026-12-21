// PROTOTYPE, throwaway. Three variants of opening real sites in the own engine,
// switchable with ?variant=, around the browser's real toolbar page.
// Nothing is fetched: every site, delay and failure is made up here.
(()=>{
const $=id=>document.getElementById(id);
const VARIANTS={A:'Word in the address line, full-page refusals',B:'Own-engine strip, refusals in the strip',C:'Tab mark and button, refusals in a card'};
let variant=new URLSearchParams(location.search).get('variant')||'A';if(!VARIANTS[variant])variant='A';
const WIKI='https://en.wikipedia.org/wiki/Web_browser',START='rust-browser:test/start',HOME='rust-browser:new-tab';

// ---- What each address does. `r` is a refusal or failure.
const R={
 no_https:['This site has no secure connection','Rust Browser tried HTTPS, and the site did not answer there. The own engine opens only encrypted pages.','',['system','retry']],
 cert_expired:['This site’s certificate is not valid','It expired on 9 April 2015, so nobody can tell whether this is really the site.','The own engine never opens a site with a bad certificate.',['retry']],
 cert_revoked:['This site’s certificate was withdrawn','The company that issued it has revoked it. Someone else may hold its key.','The own engine never opens a site with a bad certificate.',['retry']],
 file:['This is a file, not a page','The site sent a PDF document. The own engine cannot show or download files.','',['system']],
 text:['The own engine cannot show this kind of page','The site sent plain text. The own engine opens only HTML pages for now.','',['system']],
 not_found:['This site could not be found','No site answers to this name. Check the address for typing mistakes, or your internet connection.','',['retry','system']],
 no_answer:['This site is not answering','Nothing came back within 30 seconds.','If you use a VPN, it may not work with the own engine.',['retry','system']],
 redirects:['This page keeps forwarding','It forwarded more than 20 times without arriving anywhere.','',['retry','system']],
 packed:['This page could not be read','The site packed it in a way the own engine did not ask for.','',['system']],
 local:['The own engine opens only public sites','This address belongs to this computer or your own network.','',['system']],
 port:['The own engine cannot open this address','It names port 8443. The own engine connects only to the standard port, 443.','',['system']],
 login:['The own engine cannot open this address','It contains a username or password. The own engine does not send sign-in details.','',['system']],
 proxy:['The own engine cannot use your proxy yet','Windows is set to use a proxy, and connecting around it could bypass something you rely on. No real site opens in the own engine until then.','',['system']],
 lockdown:['The own engine could not start safely','The program that fetches sites could not be locked down, so nothing was fetched.','Restarting Rust Browser may help.',['retry','system']],
 network:['Loading was interrupted','The program that fetches sites stopped unexpectedly. Trying again starts it anew.','',['retry','system']],
 crashed:['This page stopped','Its page process ended unexpectedly.','Reload starts it again in a new page process.',['retry','system']],
 words:['That is not a web address','The own engine cannot search, because search pages need forms.','',['search']],
};
const S={
 [START]:{t:'Start',k:'start'},
 [WIKI]:{t:'Web browser - Wikipedia',k:'wiki'},
 'https://en.wikipedia.org/wiki/Hypertext':{t:'Hypertext - Wikipedia',k:'plain'},
 'https://danluu.com/':{t:'Dan Luu',k:'plain'},
 'https://lwn.net/':{t:'Welcome to LWN.net',k:'plain'},
 'https://slow.example.org/':{t:'A slow site',k:'plain',slow:1},
 'http://upgrade.example.org/':{to:'https://upgrade.example.org/'},'https://upgrade.example.org/':{t:'Opened over HTTPS instead',k:'plain'},
 'http://old.example.org/':{r:'no_https'},'https://expired.badssl.com/':{r:'cert_expired'},'https://revoked.badssl.com/':{r:'cert_revoked'},
 'https://www.example.org/report.pdf':{r:'file'},'https://www.example.org/robots.txt':{r:'text'},'https://nosuchsite.example/':{r:'not_found'},
 'https://silent.example.org/':{r:'no_answer',slow:1},'https://loop.example.org/':{r:'redirects'},'https://packed.example.org/':{r:'packed'},
 'https://localhost/':{r:'local',now:1},'https://example.org:8443/':{r:'port',now:1},'https://me:secret@example.org/':{r:'login',now:1},
 'https://proxy.example.org/':{r:'proxy',now:1},'https://lockdown.example.org/':{r:'lockdown',now:1},'https://network.example.org/':{r:'network'},
 'https://refuses.example.org/':{t:'403 Forbidden',k:'forbidden',n:'This site refused the request (403). It may not accept the own engine.'},
 'https://partial.example.org/':{t:'A page cut off',k:'partial',n:'The connection broke off, so this page is incomplete.',retry:1},
 'https://forwards.example.org/':{t:'We have moved',k:'plain',n:'This page wants to forward you to danluu.com.',go:'https://danluu.com/'},
 'https://crash.example.org/':{t:'A page that breaks',k:'plain',r2:'crashed'},
};
const SITUATIONS=[['A page that works','https://en.wikipedia.org/wiki/Hypertext'],['Another site','https://danluu.com/'],['Slow (try Stop)','https://slow.example.org/'],['http:// with HTTPS','http://upgrade.example.org/'],['No HTTPS','http://old.example.org/'],['Expired certificate','https://expired.badssl.com/'],['Revoked certificate','https://revoked.badssl.com/'],['A PDF file','https://www.example.org/report.pdf'],['Plain text','https://www.example.org/robots.txt'],['Name not found','https://nosuchsite.example/'],['No answer (30 s, shortened)','https://silent.example.org/'],['Site says 403','https://refuses.example.org/'],['Broke off partway','https://partial.example.org/'],['Forwards by itself','https://forwards.example.org/'],['Too many redirects','https://loop.example.org/'],['Wrongly packed','https://packed.example.org/'],['Local address','https://localhost/'],['Other port','https://example.org:8443/'],['Password in address','https://me:secret@example.org/'],['Windows proxy set','https://proxy.example.org/'],['Lockdown failed','https://lockdown.example.org/'],['Network process crashed','https://network.example.org/'],['Page process crashed','https://crash.example.org/'],['Search words typed','rust web browser']];

// ---- State
let nextId=1,theme='dark',tabs=[],active=0,panel=null,last='Right-click a link on this page to start';
const make=(engine,url)=>({id:nextId++,engine,entries:url?[{url}]:[],at:url?0:-1,loading:false,phase:'',target:'',refusal:null,note:null,pics:true});
const cur=()=>tabs.find(t=>t.id===active);
const entry=t=>t.entries[t.at];
const site=u=>S[u]||{t:hostOf(u)||u,k:'plain'};
const hostOf=u=>{try{return new URL(u).host}catch{return ''}};
function open(engine,url,front=true){const t=make(engine,null);const i=tabs.findIndex(x=>x.id===active);tabs.splice(i+1,0,t);if(front){active=t.id;panel=null}go(t,url);return t}
function commit(t,e,replace){if(replace)t.entries[t.at]=e;else{t.entries=t.entries.slice(0,t.at+1);t.entries.push(e);t.at++}}
function go(t,url,how){ // how: undefined | 'reload' | {at}
 clearTimeout(t.timer);t.refusal=null;t.note=null;let s=site(url);
 if(t.engine==='system'){if(how?.at!=null)t.at=how.at;else commit(t,{url:s.to||url},how==='reload');draw();return}
 if(url===START){if(how?.at!=null)t.at=how.at;else commit(t,{url},how==='reload');t.loading=false;t.pics=true;draw();return}
 if(s.to){url=s.to;s=site(url)}
 const refuse=()=>{t.loading=false;t.target='';
  // A: the refusal is a page of the tab. B and C: the page before stays, the address goes back.
  if(variant==='A'){if(how?.at!=null)t.at=how.at;else commit(t,{url,r:s.r||'words'},how==='reload')}else t.refusal={url,r:s.r||'words'};
  draw()};
 if(!hostOf(url)){s={r:'words'};refuse();return}
 if(s.now){refuse();return}
 t.loading=true;t.phase='waiting';t.target=url;draw();
 t.timer=setTimeout(()=>{if(s.r){refuse();return}
  if(how?.at!=null)t.at=how.at;else commit(t,{url},how==='reload');
  t.target='';t.phase='pictures';t.pics=false;t.note=s.n?{text:s.n,go:s.go,retry:s.retry}:null;draw();
  t.timer=setTimeout(()=>{t.loading=false;t.pics=true;if(s.r2){entry(t).r=s.r2}draw()},s.r2?900:1300)},s.slow?6000:1100);
}
function stop(t){clearTimeout(t.timer);t.loading=false;t.target='';t.pics=t.phase!=='pictures';draw()}
const retry=t=>{const u=t.refusal?.url||entry(t).url;if(t.refusal){t.refusal=null;go(t,u)}else{delete entry(t).r;go(t,u,'reload')}};
function out(t,url){last='Opened in the system engine, in a new tab';open('system',url||t.refusal?.url||t.target||entry(t).url)}

window.host=({action,value})=>{const t=cur();
 const known={select_tab:()=>{active=value;panel=null},close_tab:()=>close(value),new_tab:()=>{tabs.push(make('system',HOME));active=tabs.at(-1).id},
 open_test_pages:()=>{open('own',START);setTimeout(()=>{focusAddress()},50)},
 navigate:()=>{let v=String(value).trim();if(!v)return;const looks=/^[a-z]+:\/\//i.test(v)||/^[^\s]+\.[^\s]+$/.test(v)||v===START;
   if(looks&&!/^[a-z-]+:/i.test(v))v='https://'+v;try{if(looks)v=new URL(v).href}catch{}
   if(t.engine==='system'&&!looks)v='https://www.google.com/search?q='+encodeURIComponent(v);go(t,v)},
 back:()=>{const a=t.refusal?t.at:t.at-1;if(t.refusal){t.refusal=null;draw()}else if(a>=0){back(t,a)}},forward:()=>{if(t.at<t.entries.length-1)back(t,t.at+1)},
 reload:()=>retry(t),stop:()=>stop(t),home:()=>{if(t.engine==='own'){tabs.push(make('system',HOME));active=tabs.at(-1).id}else go(t,HOME)},
 duplicate_tab:()=>{const d=tabs.find(x=>x.id===value);open(d.engine,entry(d).url)},close_other_tabs:()=>{tabs=tabs.filter(x=>x.id===value);active=value},
 show_panel:()=>{panel=value},set_theme:()=>{theme=value},dismiss_notice:()=>{t.note=null}};
 if(known[action]){known[action]();draw()}};
function back(t,a){const e=t.entries[a];if(e.r){t.at=a;draw()}else go(t,e.url,{at:a})}
function close(id){const i=tabs.findIndex(t=>t.id===id);clearTimeout(tabs[i].timer);tabs.splice(i,1);if(!tabs.length)tabs.push(make('system',HOME));if(active===id)active=(tabs[i]||tabs.at(-1)).id}

// ---- Pages
const L=(u,x,extra='')=>`<a data-u="${u}" ${extra}>${x}</a>`;
function pageHtml(t){const e=entry(t),s=site(e.url),pic=`<div class="pic ${t.pics?'':'wait'}"></div>`;
 if(s.k==='start')return `<div class="site"><h1>Own engine</h1><p>Type an address above, or open one of the sites on the reading list. Scripts never run here.</p><ul>${[[WIKI,'Wikipedia'],['https://lwn.net/','LWN'],['https://danluu.com/','danluu.com']].map(x=>`<li>${L(...x)}</li>`).join('')}</ul><p><small>Test pages: Rules, Boxes, Article, Magazine, Lists, Pictures, Broken, Long.</small></p></div>`;
 if(s.k==='wiki')return `<div class="site"><h1>Web browser</h1>${pic}<p>A web browser is a program for reading pages on the ${L('https://en.wikipedia.org/wiki/Hypertext','web')}. <small>(Made-up text; the links below each show one situation. Right-click them too.)</small></p><ul>
 <li>${L('https://danluu.com/','A link to another site')}</li><li>${L('https://lwn.net/','A link that asks for a new window','data-new=1')}</li>${SITUATIONS.slice(2,14).map(([n,u])=>`<li>${L(u,n)}</li>`).join('')}</ul></div>`;
 if(s.k==='forbidden')return `<div class="site"><h1>403 Forbidden</h1><p>Your client does not have permission to view this page.</p><hr><small>nginx (this is the site’s own page)</small></div>`;
 return `<div class="site"><h1>${s.t}</h1>${pic}<p>This stands for the page at ${e.url}. It came with its text first; its picture follows.</p><p>${L(WIKI,'A link back to the article')}${s.k==='partial'?'. The second paragraph starts here and then the conn':''}</p></div>`}
const LABEL={system:'Open in system engine',retry:'Try again',search:'Search in system engine'};
function buttons(t,list){return list.map((k,i)=>`<button type="button" data-act="${k}" class="${i?'':'primary'}">${LABEL[k]}</button>`).join('')}
function bind(root,t){for(const b of root.querySelectorAll('[data-act]'))b.onclick=()=>{const k=b.dataset.act,url=t.refusal?.url||entry(t)?.url;
  if(k==='system')out(t);else if(k==='retry')retry(t);else if(k==='search')open('system','https://www.google.com/search?q='+encodeURIComponent(url));else if(k==='close'){t.refusal=null;draw()}else if(k==='go'){go(t,t.note.go)}else if(k==='hide'){t.note=null;draw()}}}

// ---- Drawing
const el=(tag,id)=>{const e=document.createElement(tag);e.id=id;return e};
const pa=el('div','pa');document.body.append(pa);
const chip=el('button','eng-chip');chip.type='button';chip.textContent='Own engine';$('security').after(chip);
const bar=el('div','eng-bar');$('nav').after(bar);
const outBtn=el('button','eng-out');outBtn.type='button';outBtn.innerHTML='<svg class="icon" viewBox="0 0 24 24"><path d="M10 6H6v12h12v-4M13 5h6v6M19 5l-8 8"/></svg>System engine';outBtn.title='Open this page in the system engine, in a new tab';$('location').after(outBtn);
const card=el('div','eng-card');card.setAttribute('role','dialog');document.body.append(card);
const part=document.createElement('div');part.className='eng-part';$('site-connection-info').append(part);
$('own-engine-pages').firstChild.textContent='New own engine tab';
chip.onclick=()=>$('security').click();outBtn.onclick=()=>{out(cur());draw()};
// Tab and bookmark menus get one item each.
const tm=document.createElement('button');tm.className='proto';tm.type='button';tm.setAttribute('role','menuitem');$('tab-menu-duplicate').after(tm);
tm.onclick=()=>{const t=tabs.find(x=>x.id===menuTab);closeDropdown(false);if(!t)return;t.engine==='own'?out(t,entry(t).url):open('own',entry(t).url)};
let menuTab=0;document.addEventListener('contextmenu',e=>{const n=e.target.closest('[data-tab-id]');if(n){menuTab=Number(n.dataset.tabId);const t=tabs.find(x=>x.id===menuTab);tm.textContent=t.engine==='own'?'Open in system engine':'Open in own engine';tm.disabled=!/^https?:/.test(entry(t)?.url||'')}},true);

function draw(){const t=cur(),own=t.engine==='own',e=entry(t),url=(t.loading&&t.target)||(e&&e.url)||'',s=e?site(e.url):{},isWeb=/^https?:/.test(url);
 const failed=!!(e&&e.r&&!t.loading&&e.r!=='crashed'),home=url===HOME;
 const note=own&&t.note&&variant!=='B'&&!(t.note.go||t.note.retry)?t.note.text:own&&t.note&&variant!=='B'?t.note.text:'';
 render({zoom_percent:100,page_tools:isWeb,diagnostics:null,private:false,restore_session:true,
  settings:{theme,search_engine:'google',history_enabled:true,automatic_suspension:true,suspend_after_seconds:300,favorites:[],show_recent:false,save_passwords:false,autofill:false,extensions:[],vertical_tabs:false,newtab_background:'plain',count_blocked:false,bookmarks_bar:false,built_in_blocker:true,own_engine:true},
  security:{origin:isWeb?new URL(url).origin:url===START?'Test page':home?'New tab':'No website origin',scheme:isWeb?'https':url===START||home?'local':'none',message:failed?'Nothing was opened.':own&&isWeb?'HTTPS encrypts this connection. It does not establish that the website is trustworthy.':isWeb?'HTTPS encrypts this connection. It does not establish that the website is trustworthy.':'No website connection.'},
  permission_prompt:null,permission_seconds:null,busy:false,url:url===START?HOME:url,loading:t.loading,failed,back:t.at>0||!!(t.refusal&&e),forward:t.at<t.entries.length-1,message:'',
  tabs:tabs.map(x=>{const y=entry(x);return{id:x.id,title:y?.r&&y.r!=='crashed'?(hostOf(y.url)||'Not opened'):y?(y.url===HOME?'New tab':site(y.url).t):hostOf(x.target||x.refusal?.url||'')||'Own engine',active:x.id===active,pinned:false,keep_awake:false,phase:'active',loading:x.loading,favicon:''}}),
  active_id:active,search_engine:'google',notice:note,notice_kind:'info',panel:panel||(home?'new_tab':null),menu_open:false,library_panel:null,vertical_tabs:false,maximized:true,fullscreen:false,fullscreen_notice:null,controls_in_library:false,blocked:null,count_blocked:false,password_import:null,extensions:[],
  built_in_blocker:{name:'uBlock Origin',enabled:true,active:true,detail:'',can_update:false},extension_popup:null,
  library:{permissions:[],bookmarks:[],folders:[],history:[],bar:[],menu:null,page_bookmark:null,top_sites:[]},library_folder:null,history_enabled:true,downloads:[],
  profiles:[{id:'default',name:'Default',color:'blue',current:true,open:true}],profile_colors:['blue'],can_add_profile:true,own_engine_available:true,own_page:false,own_page_hung:false});
 // Notice buttons (A and C): beside the notice.
 document.querySelectorAll('.note-act').forEach(x=>x.remove());
 if(note){const acts=t.note.go?['go']:t.note.retry?['retry']:['system'];for(const k of acts){const b=document.createElement('button');b.className='note-act';b.type='button';b.dataset.act=k;b.textContent=k==='go'?'Go to '+hostOf(t.note.go):LABEL[k];$('notice').after(b)}bind($('notice-row'),t)}
 chip.hidden=!(own&&variant==='A');outBtn.hidden=!(own&&variant==='C');outBtn.disabled=!isWeb;
 // The site panel says which engine draws the page.
 part.innerHTML=own?`<p><b>Own engine (experimental)</b></p><p class="muted">Rust Browser’s own engine draws this page. Scripts are off, so some pages look broken or empty. It keeps no cookies.</p>${isWeb?'<div class="dropdown-actions"><button type="button" data-act="system">Open in system engine</button></div>':''}`:'';part.hidden=!own;bind(part,t);
 $('site-settings').hidden=own;
 // C: a mark on every own-engine tab.
 document.querySelectorAll('.eng-mark').forEach(x=>x.remove());
 if(variant==='C')for(const x of tabs)if(x.engine==='own'){const m=document.createElement('span');m.className='eng-mark';m.textContent='OWN';m.title='Drawn by the own engine';document.querySelector(`[data-tab-id="${x.id}"] .close`)?.before(m)}
 // B: the strip.
 bar.hidden=!(own&&variant==='B');
 if(!bar.hidden){const r=t.refusal&&R[t.refusal.r];bar.dataset.kind=r?'refused':'';
  bar.innerHTML=r?`<div class="txt"><b>${r[0]}</b><br>${r[1]} ${r[2]}<br><span class="muted">${t.refusal.url}</span></div>${buttons(t,r[3])}<button type="button" data-act="close">Close</button>`
  :t.note?`<div class="txt"><b>Own engine</b> &nbsp;${t.note.text}</div>${t.note.go?`<button type="button" data-act="go">Go to ${hostOf(t.note.go)}</button>`:t.note.retry?'<button type="button" data-act="retry">Try again</button>':''}<button type="button" data-act="system">Open in system engine</button>`
  :`<div class="txt"><b>Own engine</b> &nbsp;<span class="muted">${t.loading?(t.phase==='waiting'?'Waiting for '+hostOf(t.target)+'…':'Loading pictures…'):'Scripts are off. Some pages look broken or empty.'}</span></div>${isWeb?'<button type="button" data-act="system">Open in system engine</button>':''}`;bind(bar,t)}
 // C: the card.
 card.hidden=!(own&&variant==='C'&&t.refusal);
 if(!card.hidden){const r=R[t.refusal.r];card.innerHTML=`<h2>${r[0]}</h2><p class="addr">${t.refusal.url}</p><p>${r[1]}</p>${r[2]?`<p class="hint">${r[2]}</p>`:''}<div class="acts"><button type="button" data-act="close">Close</button>${buttons(t,r[3])}</div>`;card.style.left=$('location').getBoundingClientRect().left+'px';bind(card,t)}
 // The page area.
 const r=e&&e.r&&R[e.r];pa.hidden=home||!!panel;pa.className=!e||r?'browser':'';
 pa.innerHTML=r?`<div class="own-msg"><h1>${r[0]}</h1><p>${r[1]}</p>${r[2]?`<p class="hint">${r[2]}</p>`:''}<p class="addr">${e.url}</p><div class="acts">${buttons(t,r[3])}</div></div>`:e?home?'':pageHtml(t):`<div class="own-msg"><p class="hint">${t.loading?'':'Nothing is open in this tab.'}</p></div>`;bind(pa,t);
 $('what').textContent=`${own?'Own engine':'System engine'} · ${t.loading?(t.phase==='waiting'?'waiting for the first answer, page before stays':'text shown, pictures arriving'):t.refusal?'refused, page before stays':r?'refused, own page in the tab':'idle'} · back list ${t.at+1}/${t.entries.length} · ${last}`;
 $('pv').textContent=variant+': '+VARIANTS[variant];
}

// ---- Links and the page's right-click menu
pa.addEventListener('click',e=>{const a=e.target.closest('a[data-u]');if(!a)return;const t=cur();if(a.dataset.new||e.ctrlKey){open(t.engine,a.dataset.u,!e.ctrlKey);last=e.ctrlKey?'Ctrl+click: new tab behind, same engine':'Asked for a new window: new tab in front, same engine';draw()}else go(t,a.dataset.u)});
pa.addEventListener('auxclick',e=>{const a=e.target.closest('a[data-u]');if(a&&e.button===1){open(cur().engine,a.dataset.u,false);draw()}});
let pm=null;const closePm=()=>{pm?.remove();pm=null};
addEventListener('pointerdown',e=>{if(pm&&!pm.contains(e.target))closePm()},true);addEventListener('keydown',e=>{if(e.key==='Escape'){if(pm)closePm();else if(cur().loading)stop(cur());else if(cur().refusal){cur().refusal=null;draw()}}});
pa.addEventListener('contextmenu',e=>{e.preventDefault();closePm();const t=cur(),a=e.target.closest('a[data-u]'),own=t.engine==='own';if(pa.className==='browser')return;
 const web=/^https?:/.test(entry(t).url),u=a?.dataset.u;
 const items=a?own?[['Open link in new tab',()=>open('own',u,false)],['Open link in system engine',()=>out(t,u)],null,['Copy link',()=>{}]]
   :[['Open link in new tab',()=>open('system',u,false)],['Open link in new window',null],['Open link in own engine',()=>open('own',u)],null,['Copy link',()=>{}],['Inspect',null]]
  :own?[['Back',t.at>0?()=>back(t,t.at-1):null],['Reload',()=>retry(t)],null,['Copy',null],['Find in page',null],null,['Open page in system engine',web?()=>out(t,entry(t).url):null]]
   :[['Back',null],['Refresh',()=>{}],['Save as',null],['Print',null],null,['Open page in own engine',()=>open('own',entry(t).url)],null,['Inspect',null]];
 pm=el('div','pm');pm.innerHTML=`<div class="who">${own?'Drawn by Rust Browser':'WebView2’s own menu, with one item added'}</div>`;
 for(const i of items){if(!i){pm.append(document.createElement('hr'));continue}const b=document.createElement('button');b.textContent=i[0];b.disabled=!i[1];b.onclick=()=>{closePm();last='Menu: '+i[0];i[1]();draw()};pm.append(b)}
 document.body.append(pm);pm.style.left=Math.min(e.clientX,innerWidth-260)+'px';pm.style.top=Math.min(e.clientY,innerHeight-60-pm.offsetHeight)+'px'});

// ---- The prototype's bar
const proto=el('div','proto');proto.innerHTML=`<button id="p-prev" aria-label="Previous variant">←</button><span id="pv"></span><button id="p-next" aria-label="Next variant">→</button><select id="p-sit"><option value="">Try a situation in an own-engine tab…</option>${SITUATIONS.map(([n,u])=>`<option value="${u}">${n}</option>`).join('')}</select><button id="p-theme">Theme</button><span id="what"></span>`;document.body.append(proto);
function turn(d){const k=Object.keys(VARIANTS);variant=k[(k.indexOf(variant)+d+k.length)%k.length];history.replaceState(null,'','?variant='+variant);
 for(const t of tabs){t.refusal=null;clearTimeout(t.timer);t.loading=false;t.target='';t.entries=t.entries.filter(e=>!e.r);t.at=Math.min(t.at,t.entries.length-1)}draw()}
$('p-prev').onclick=()=>turn(-1);$('p-next').onclick=()=>turn(1);
addEventListener('keydown',e=>{if(e.target.closest?.('input,textarea,select,[role=tab]')||e.altKey)return;if(e.key==='ArrowLeft')turn(-1);if(e.key==='ArrowRight')turn(1)});
$('p-theme').onclick=()=>{const k=['dark','black','slate','plum','light'];theme=k[(k.indexOf(theme)+1)%5];draw()};
$('p-sit').onchange=e=>{const u=e.target.value;e.target.value='';if(!u)return;if(cur().engine!=='own')open('own',START);last='Tried: '+u;go(cur(),u)};

tabs=[make('system',WIKI)];active=tabs[0].id;
const q=new URLSearchParams(location.search);if(q.get('own')){tabs.push(make('own',WIKI));active=tabs[1].id}if(q.get('try')){go(cur(),q.get('try'))}
draw();
})();
