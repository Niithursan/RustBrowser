// PROTOTYPE, throwaway. Who draws typing, lists and questions in an own-engine tab?
// ?variant=A|B|C for the controls, &ask=1|2|3 for the browser's questions.
// The page area holds no real form controls: caret, marking, undo and lists are made
// here, because the own engine will have to make them. Nothing is sent anywhere.
(()=>{
const $=id=>document.getElementById(id),esc=s=>String(s).replace(/[&<>"]/g,c=>'&#'+c.charCodeAt(0)+';');
const VARIANTS={A:['The page draws everything','Lists are part of the page’s picture and end at its edge. The browser learns nothing until the form is sent.'],
 B:['The page draws fields, the browser draws lists','The browser gets a list’s words when it opens, shows them in its own style, also past the page’s edge, and answers with a number.'],
 C:['The browser lays its own box over the field','A Windows edit box while typing. The page hears the text when you leave the field. Lists get a search box.']};
const ASKS={1:'card under the address',2:'full page',3:'bar under the toolbar'};
const q=new URLSearchParams(location.search);let variant=VARIANTS[q.get('variant')]?q.get('variant'):'A',ask=ASKS[q.get('ask')]?+q.get('ask'):1;
const SITE='https://forum.example.org/',HOST='forum.example.org',OTHER='payments.example.net';
const LONG=['All regions','Argentina','Australia','Austria','Belgium (fr)','Belgium (nl)','Brazil','Bulgaria','Canada (en)','Canada (fr)','Catalonia','Chile','China','Colombia','Croatia','Czech Republic','Denmark','Estonia','Finland','France','Germany','Greece','Hong Kong','Hungary','Iceland','India (en)','Indonesia (en)','Ireland','Israel (en)','Italy','Japan','Korea','Latvia','Lithuania','Malaysia (en)','Mexico','Netherlands','New Zealand','Norway','Poland','Portugal','Romania','Singapore','Slovakia','Slovenia','Spain','Sweden','Switzerland (de)','Taiwan','Turkey','Ukraine','United Kingdom','United States'];
const C={user:{k:'text',n:'Username'},pass:{k:'text',pw:1,n:'Password'},off:{k:'text',off:1,n:'Member since'},big:{k:'text',cls:'own',n:'Search',ph:'Styled by the page'},
 about:{k:'text',area:1,n:'About you'},keep:{k:'check',n:'Keep me signed in'},mail:{k:'check',n:'Email me answers'},
 style:{k:'radio',n:'Style',o:['Oxygen','Air','Cobalt']},leave:{k:'radio',gov:1,n:'Irregular hours?',o:['Yes','No']},
 section:{k:'select',n:'Section',o:['any','main','contrib','non-free']},region:{k:'select',n:'Region',o:LONG},jump:{k:'select',n:'Jump to forum',o:LONG.map((x,i)=>'Forum '+(i+1)+': '+x)},
 save:{k:'button',l:'Save'},other:{k:'button',l:'Pay (goes to another site)'},reset:{k:'button',l:'Reset'},slow:{k:'button',l:'Save on a slow site'},broken:{k:'button',l:'Save, and the connection breaks'},go:{k:'button',l:'Go'},link:{k:'link'}};
const ORDER=['user','pass','keep','big','about','mail','style','leave','section','region','save','other','slow','broken','reset','link','jump','go'];
const fresh=()=>({user:'nithu',pass:'',off:'2026-12-31',big:'',about:'I like trains.\nAnd long walks.',keep:false,mail:true,style:0,leave:-1,section:1,region:0,jump:0});
let V=fresh(),ed={},foc=null,kb=false,list=null,down=null,zoom=1,theme='dark',last='Click into a field, or press Tab',who='';
let hist=[{page:'form'}],at=0,loading=0,question=null,panel=null,answer=null,clip='';
const now=()=>hist[at];

// ---- Editing: what the page process would have to do (A, B), or Windows (C).
const E=id=>ed[id]??={a:V[id].length,c:V[id].length,undo:[],redo:[],kind:''};
const range=id=>{const e=E(id);return[Math.min(e.a,e.c),Math.max(e.a,e.c)]};
function change(id,text,kind){const e=E(id),[s,t]=range(id),v=V[id];if(!C[id].area)text=text.replace(/[\r\n]+/g,' ');
 if(!text&&s===t)return;if(kind!=='type'||e.kind!=='type'||/\s/.test(text))e.undo.push({v,a:e.a,c:e.c});e.redo=[];e.kind=kind;V[id]=v.slice(0,s)+text+v.slice(t);e.a=e.c=s+text.length}
function undo(id,from,to){const e=E(id),u=e[from].pop();if(!u)return;e[to].push({v:V[id],a:e.a,c:e.c});V[id]=u.v;e.a=u.a;e.c=u.c;e.kind=''}
const word=(v,i,d)=>{if(d<0){while(i>0&&/\s/.test(v[i-1]))i--;while(i>0&&/\S/.test(v[i-1]))i--}else{while(i<v.length&&/\S/.test(v[i]))i++;while(i<v.length&&/\s/.test(v[i]))i++}return i};
const chosen=id=>{const[s,t]=range(id);return V[id].slice(s,t)};
function copy(id,cut){if(C[id].pw){last='Nothing copied: passwords are never copied';return}if(!chosen(id))return;clip=chosen(id);navigator.clipboard?.writeText(clip).catch(()=>{});if(cut)change(id,'','cut');last=(cut?'Cut':'Copied')+' “'+clip.slice(0,30)+'”'}
async function paste(id){let t=clip;try{t=await navigator.clipboard.readText()}catch{}change(id,t,'paste');last='Pasted. The page hears the clipboard only now';draw()}

// ---- Drawing the page
const isFoc=(id,i)=>foc===id&&(i===undefined||i===C[id].at);
const ring=(id,i)=>isFoc(id,i)&&(kb||C[id].k==='text')?'foc':'';
function ctl(id){const c=C[id],v=V[id];
 if(c.k==='text'){const shown=c.pw?'•'.repeat(v.length):v;let h;
  if(foc===id&&!c.off){const[s,t]=range(id),e=E(id),car='<span class="caret"></span>',mid=s===t?car:(e.c===s?car:'')+`<span class="m">${esc(shown.slice(s,t))}</span>`+(e.c===t?car:'');h=esc(shown.slice(0,s))+mid+esc(shown.slice(t))+(c.area?'\u200b':'')}
  else h=esc(shown)+(c.area?'\u200b':'');if(!v&&c.ph)h+=`<span class="ph">${c.ph}</span>`;
  return`<span class="f ${c.area?'area':''} ${c.cls||''} ${c.off?'off':''} ${ring(id)}" data-c="${id}">${h}</span>`}
 if(c.k==='check')return`<span class="t" data-c="${id}"><span class="k ${v?'on':''} ${ring(id)}">${v?'✓':''}</span>${c.n}</span>`;
 if(c.k==='radio')return c.o.map((o,i)=>`<span class="${c.gov?'gov':'t'}" data-c="${id}" data-i="${i}"><span class="k round ${v===i?'on':''} ${ring(id,i)}"></span>${o}</span>`).join('');
 if(c.k==='select')return`<span class="s ${ring(id)}" data-c="${id}">${esc(c.o[v])}<i>▼</i></span>`;
 if(c.k==='button')return`<span class="b ${c.main?'main':''} ${down===id?'down':''} ${loading&&id!=='reset'?'wait':''} ${ring(id)}" data-c="${id}">${c.l}</span>`;
 return`<span class="lnk ${ring(id)}" data-c="${id}">An ordinary link</span>`}
const row=id=>`<div class="r"><b>${C[id].n}</b>${ctl(id)}</div>`;
function formHtml(){return`<h1>Edit your profile</h1><p><small>A made-up forum. Try the mouse, then Tab, arrows, Space and Enter alone.</small></p>
 ${row('user')}${row('pass')}${row('off')}<div class="r"><b></b>${ctl('keep')}</div>${row('big')}${row('about')}<div class="r"><b></b>${ctl('mail')}</div>${row('style')}
 <h2>Buttons drawn by the page, as on GOV.UK</h2>${ctl('leave')}<h2>Lists</h2>${row('section')}${row('region')}
 <div class="r" style="margin-top:20px">${['save','other','slow'].map(ctl).join('')}</div><div class="r">${['broken','reset','link'].map(ctl).join('')}</div>
 <p>${'Some more text, so that the page is long enough to scroll. '.repeat(6)}</p>${row('jump').replace('</div>',ctl('go')+'</div>')}`}
const nice=(id,v)=>C[id].pw?'•'.repeat(v.length):C[id].k==='select'?C[id].o[v]:C[id].k==='radio'?(C[id].o[v]??'(none)'):v===true?'yes':v===false?'no':v;
function answerHtml(){return`<h1>Your profile was saved</h1><p>This is the answer to the form. Now try <b>Reload</b>, <b>Back</b> and <b>Forward</b> in the toolbar.</p><table>${Object.entries(now().sent).filter(([k])=>C[k].n&&!C[k].off).map(([k,v])=>`<tr><td>${C[k].n}</td><td>${esc(nice(k,v))}</td></tr>`).join('')}</table>`}
const MSG={gone:['This page was the answer to a form','Rust Browser no longer has that answer, and it never sends a form again by itself.',[['form','Open the form again'],['','Open in system engine']]],
 maybe:['The connection broke after the form was sent',HOST+' may or may not have received it. Look there before you send it again, or something may be posted or changed twice.',[['back','Back to the form'],['','Open in system engine']]]};
const QS={other:()=>['Send this form to '+OTHER+'?',HOST+' wants to send what you filled in'+(V.pass?', including a password,':'')+' to another site.','Don’t send','Send'],
 again:()=>['Send the form again?','This page is the answer to a form you sent to '+HOST+'. Loading it again sends the form again, which can post or change something twice.','Cancel','Send again']};
const acts=l=>`<div class="acts">${l.map(([a,t,c])=>`<button type="button" data-act="${a}" class="${c||''}">${t}</button>`).join('')}</div>`;
const el=(tag,id)=>{const e=document.createElement(tag);e.id=id;return e};
const pa=el('div','pa'),clipBox=el('div','clip');pa.tabIndex=0;pa.setAttribute('aria-label','Page');document.body.append(pa,clipBox);
const askBar=el('div','ask-bar');$('nav').after(askBar);const card=el('div','card');card.setAttribute('role','alertdialog');document.body.append(card);

function drawPage(){const p=now(),full=question&&ask===2,m=MSG[p.gone?'gone':p.page];document.body.dataset.v=variant;
 pa.hidden=!!panel;pa.className=(full||m?'browser':'')+(document.activeElement===pa?'':' away')+(question&&ask===1?' dim':'');
 const scr={};pa.querySelectorAll('.f').forEach(f=>scr[f.dataset.c]=[f.scrollLeft,f.scrollTop]);const y=pa.scrollTop;
 if(full){const t=QS[question.q]();pa.innerHTML=`<div class="own-msg"><h1>${t[0]}</h1><p>${t[1]}</p>${acts([['no',t[2],'primary'],['yes',t[3]]])}</div>`}
 else if(m)pa.innerHTML=`<div class="own-msg"><h1>${m[0]}</h1><p>${m[1]}</p><p class="hint">${SITE}profile</p>${acts(m[2].map((x,i)=>[...x,i?'':'primary']))}</div>`;
 else pa.innerHTML=`<div class="site" style="zoom:${zoom}">${p.page==='form'?formHtml():answerHtml()}</div>`;
 pa.scrollTop=y;pa.querySelectorAll('.f').forEach(f=>{const s=scr[f.dataset.c];if(s)[f.scrollLeft,f.scrollTop]=s});
 const c=pa.querySelector('.caret'),f=c?.closest('.f');if(f){const a=c.getBoundingClientRect(),b=f.getBoundingClientRect();
  if(a.left>b.right-8)f.scrollLeft+=(a.left-b.right+24)/zoom;if(a.left<b.left+4)f.scrollLeft-=(b.left-a.left+24)/zoom;
  if(a.bottom>b.bottom-2)f.scrollTop+=(a.bottom-b.bottom+4)/zoom;if(a.top<b.top+2)f.scrollTop-=(b.top-a.top+4)/zoom}
 drawList();
 $('what').textContent=last;$('what').title=$('pv').title=VARIANTS[variant][1];$('pv').textContent=`${variant}: ${VARIANTS[variant][0]}`;$('p-ask').textContent=`Questions ${ask}: ${ASKS[ask]}`;$('p-zoom').textContent=zoom*100+'%'}
function draw(){const p=now(),url=SITE+(p.page==='form'?'profile':'saved');
 render({zoom_percent:zoom*100,page_tools:true,diagnostics:null,private:false,restore_session:true,
  settings:{theme,search_engine:'google',history_enabled:true,automatic_suspension:true,suspend_after_seconds:300,favorites:[],show_recent:false,save_passwords:false,autofill:false,extensions:[],vertical_tabs:false,newtab_background:'plain',count_blocked:false,bookmarks_bar:false,built_in_blocker:true,own_engine:true},
  security:{origin:'https://'+HOST,scheme:'https',message:'HTTPS encrypts this connection. It does not establish that the website is trustworthy.'},
  permission_prompt:null,permission_seconds:null,busy:false,url,loading:!!loading,failed:false,back:at>0,forward:at<hist.length-1,message:'',
  tabs:[{id:1,title:p.page==='form'?'Edit your profile':'Saved',active:true,pinned:false,keep_awake:false,phase:'active',loading:!!loading,favicon:''}],
  active_id:1,search_engine:'google',notice:'',notice_kind:'info',panel,menu_open:false,library_panel:null,vertical_tabs:false,maximized:true,fullscreen:false,fullscreen_notice:null,controls_in_library:false,blocked:null,count_blocked:false,password_import:null,extensions:[],
  built_in_blocker:{name:'uBlock Origin',enabled:true,active:true,detail:'',can_update:false},extension_popup:null,
  library:{permissions:[],bookmarks:[],folders:[],history:[],bar:[],menu:null,page_bookmark:null,top_sites:[]},library_folder:null,history_enabled:true,downloads:[],
  profiles:[{id:'default',name:'Default',color:'blue',current:true,open:true}],profile_colors:['blue'],can_add_profile:true,own_engine_available:true,own_page:true,own_page_hung:false});
 const t=question&&QS[question.q]();askBar.hidden=!(t&&ask===3);card.hidden=!(t&&ask===1);
 if(!askBar.hidden)askBar.innerHTML=`<span><b>${t[0]}</b> ${t[1]}</span><button type="button" data-act="no">${t[2]}</button><button type="button" data-act="yes">${t[3]}</button>`;
 if(!card.hidden){card.innerHTML=`<h2>${t[0]}</h2><p>${t[1]}</p>${acts([['no',t[2]],['yes',t[3]]])}`;const b=$('location').getBoundingClientRect();card.style.left=b.left+'px';card.style.top=b.bottom+6+'px'}
 drawPage()}

// ---- Lists that drop down
function openList(id){list={id,hot:V[id],q:''};last=variant==='A'?'The page drew the list':'The browser drew the list; the page waits for a number';draw()}
function closeList(take){if(!list)return;if(take){V[list.id]=list.hot;last='Chose “'+C[list.id].o[list.hot]+'”'}list=null;draw()}
const rows=()=>C[list.id].o.map((t,i)=>[t,i]).filter(([t])=>!list.q||t.toLowerCase().includes(list.q.toLowerCase()));
function drawList(){clipBox.innerHTML='';$('pop')?.remove();if(!list)return;const s=pa.querySelector(`[data-c=${list.id}]`);if(!s)return;const r=s.getBoundingClientRect(),box=pa.getBoundingClientRect(),d=el('div','pop');
 const html=rows().map(([t,i])=>`<div data-i="${i}" class="${i===list.hot?'hot':''}">${esc(t)}</div>`).join('')||'<div class="hint">No matches</div>';
 if(variant==='A'){d.className='list';d.innerHTML=html;clipBox.append(d);d.style.fontSize=14*zoom+'px';d.style.lineHeight=22*zoom+'px';d.style.minWidth=r.width+'px';d.style.left=r.left+'px';
  const below=box.bottom-r.bottom,above=r.top-box.top,want=Math.min(d.scrollHeight+2,442*zoom),up=want>below&&above>below;d.style.maxHeight=Math.min(want,up?above:below)+'px';if(up)d.style.bottom=box.bottom-r.top+'px';else d.style.top=r.bottom-box.top+'px'}
 else{const find=variant==='C';d.className='list browser'+(find?' find':'');d.innerHTML=find?`<div class="q">${esc(list.q)}<span class="caret"></span>${list.q?'':'<span class="ph"> Type to search '+C[list.id].o.length+' choices</span>'}</div><div class="rows">${html}</div>`:html;document.body.append(d);d.style.minWidth=r.width+'px';d.style.left=r.left+'px';
  const below=innerHeight-r.bottom-8,want=Math.min(d.scrollHeight+2,find?440:570),h=Math.min(want,innerHeight-16);d.style.maxHeight=h+'px';d.style.top=(want<=below?r.bottom+4:Math.max(8,r.top-4-h))+'px'}
 d.querySelector('.hot')?.scrollIntoView({block:'nearest'});
 d.onmousemove=e=>{const i=e.target.dataset?.i;if(i===undefined||+i===list.hot)return;d.querySelector('.hot')?.classList.remove('hot');e.target.classList.add('hot');list.hot=+i};
 d.onmousedown=e=>{e.preventDefault()};d.onclick=e=>{const i=e.target.dataset?.i;if(i===undefined)return;list.hot=+i;closeList(true)}}
let ahead='',aheadAt=0;
function jumpTo(id,ch,from){const t=Date.now();ahead=t-aheadAt>1000?ch:ahead+ch;aheadAt=t;const o=C[id].o,n=o.length,a=ahead.toLowerCase();for(let k=ahead.length===1?1:0;k<=n;k++){const i=(from+k)%n;if(o[i].toLowerCase().startsWith(a))return i}return from}

// ---- Pressing and sending
function press(id){const c=C[id];
 if(c.k==='check'){V[id]=!V[id];last=c.n+': '+(V[id]?'ticked':'not ticked');draw();return}
 if(id==='reset'){V=fresh();ed={};last='The form is as the site sent it';draw();return}
 if(id==='link'){last='The link was followed';draw();return}
 if(loading){last='Already waiting for the answer, so this press does nothing';draw();return}
 if(id==='other'){question={q:'other'};last='The browser asks, because the form leads to another site';draw();focusAsk();return}
 send(id)}
function send(id){last='Sent by “'+C[id].l+'”. Waiting for the answer';const sent={...V};loading=setTimeout(()=>{loading=0;now().v={...V,pass:''};now().y=pa.scrollTop;hist=hist.slice(0,at+1);hist.push(id==='broken'?{page:'maybe'}:{page:'answer',sent});at++;foc=null;last='The answer came';pa.scrollTop=0;draw()},id==='slow'?5000:500);draw()}
function focusAsk(){setTimeout(()=>document.querySelector('[data-act=no]')?.focus(),0)}
function answerAsk(yes){const k=question.q;question=null;if(yes){if(k==='other')send('other');else{loading=setTimeout(()=>{loading=0;last='Sent a second time, because you said so';draw()},600);last='Sending again'}}else last='Nothing was sent';draw();pa.focus()}
function move(d){if(question){question=null}const n=at+d;if(n<0||n>=hist.length)return;if(now().page==='form')now().v={...V,pass:''};at=n;foc=null;list=null;const p=now();if(p.page==='form'){V=p.v||fresh();ed={};last='The form came back as you left it, without the password. Nothing was sent'}else last=p.gone?'The answer is no longer kept':'Shown from memory. Nothing was sent';draw();pa.scrollTop=p.y||0}
window.host=({action,value})=>{const k={back:()=>move(-1),forward:()=>move(1),stop:()=>{clearTimeout(loading);loading=0;last='Stopped. The form can be sent again';draw()},
 reload:()=>{if(now().page==='answer'){question={q:'again'};draw();focusAsk()}else{last='Loaded again. What was typed stays';draw()}},show_panel:()=>{panel=value;draw()},set_theme:()=>{theme=value;draw()}};k[action]?.()};
document.addEventListener('click',e=>{const a=e.target.closest('[data-act]')?.dataset.act;if(a==='yes'||a==='no')answerAsk(a==='yes');else if(a==='back')move(-1);else if(a==='form'){hist=[{page:'form'}];at=0;V=fresh();ed={};draw()}});

// ---- Mouse
function hit(id,x,y){const f=pa.querySelector(`.f[data-c=${id}]`),b=f.getBoundingClientRect();x=Math.max(b.left+4,Math.min(x,b.right-4));y=Math.max(b.top+4,Math.min(y,b.bottom-4));
 const p=document.caretPositionFromPoint(x,y);if(!p||!f.contains(p.offsetNode))return V[id].length;let n=0;const w=document.createTreeWalker(f,NodeFilter.SHOW_TEXT);
 if(p.offsetNode.nodeType!==3){const first=f.getClientRects()[0];return x<first.left+first.width/4?0:V[id].length}
 for(let t;t=w.nextNode();){if(t===p.offsetNode)return Math.min(n+p.offset,V[id].length);n+=t.length}return V[id].length}
let drag=null;
pa.addEventListener('mousedown',e=>{if(e.target.closest('[data-act]'))return;e.preventDefault();pa.focus();kb=false;if(question)return;const c=e.target.closest('[data-c]'),id=c?.dataset.c;
 if(list){const same=list.id===id;list=null;if(same){draw();return}}
 if(!id||C[id].off){foc=null;draw();return}
 const k=C[id].k;if(e.button===2){if(k==='text'){const at=hit(id,e.clientX,e.clientY),[s,t]=foc===id?range(id):[0,0];foc=id;if(at<s||at>t||s===t){E(id).a=E(id).c=at}}draw();return}if(e.button)return;
 const was=foc;foc=id;
 if(k==='text'){const i=hit(id,e.clientX,e.clientY),s=E(id),v=V[id];s.kind='';if(e.detail===2){s.a=word(v,i+(/\S/.test(v[i]||' ')?1:0),-1);s.c=word(v,i,1);while(s.c>s.a&&/\s/.test(v[s.c-1]))s.c--}else if(e.detail>2){s.a=0;s.c=v.length}else{s.c=i;if(!(e.shiftKey&&was===id))s.a=i;drag=id}last='Typing goes into '+C[id].n;drawPage()}
 else if(k==='select')openList(id);else if(k==='radio'){C[id].at=+c.dataset.i;V[id]=C[id].at;last=C[id].n+': '+C[id].o[V[id]];draw()}
 else{down=id;draw()}});
addEventListener('mousemove',e=>{if(drag&&e.buttons&1){E(drag).c=hit(drag,e.clientX,e.clientY);drawPage()}});
addEventListener('mouseup',e=>{drag=null;if(!down)return;const id=down,on=e.target.closest?.('[data-c]')?.dataset.c===id;down=null;if(on)press(id);else draw()});
pa.addEventListener('scroll',()=>{if(list){list=null;draw()}});
pa.addEventListener('focus',()=>drawPage());pa.addEventListener('blur',()=>{if(pa.isConnected){list=null;drawPage()}});

// ---- Keyboard
function step(d){const o=now().page==='form'?ORDER:[];let i=foc?o.indexOf(foc)+d:d>0?0:o.length-1;if(i<0||i>=o.length||!o.length){foc=null;last='Tab left the page: the keyboard is in the toolbar';$('address').focus();draw();return}
 foc=o[i];kb=true;const c=C[foc];if(c.k==='text'){E(foc).a=c.area?E(foc).c:0;if(!c.area)E(foc).c=V[foc].length}if(c.k==='radio')c.at=Math.max(0,V[foc]);last='Tab: '+(c.n||c.l||'link');draw();pa.querySelector('.foc')?.scrollIntoView({block:'nearest'});
}
function sendByEnter(){last='Enter sends the form with its first button';press('save')}
pa.addEventListener('keydown',e=>{if(question||e.target.closest('[data-act]')){if(e.key==='Escape'&&question){answerAsk(false)}return}
 const k=e.key,ctl=e.ctrlKey,sh=e.shiftKey,id=foc,c=id&&C[id],done=()=>{e.preventDefault();e.stopPropagation()};
 if(k==='Tab'&&!ctl){done();if(list){V[list.id]=list.hot;list=null}step(sh?-1:1);return}
 if(list){const r=rows().map(x=>x[1]),p=r.indexOf(list.hot),to={ArrowDown:p+1,ArrowUp:p-1,Home:0,End:r.length-1,PageDown:p+10,PageUp:p-10}[k];
  if(to!==undefined&&!(e.altKey)){done();list.hot=r[Math.max(0,Math.min(r.length-1,to))]??list.hot;draw()}
  else if(k==='Enter'||(k===' '&&variant!=='C')||e.altKey&&k==='ArrowUp'){done();closeList(r.length>0)}else if(k==='Escape'){done();last='Esc closed the list; nothing changed';closeList(false)}
  else if(variant==='C'&&(k.length===1&&!ctl||k==='Backspace')){done();list.q=k==='Backspace'?list.q.slice(0,-1):list.q+k;const n=rows();if(n.length&&!n.some(x=>x[1]===list.hot))list.hot=n[0][1];draw()}
  else if(k.length===1&&!ctl){done();list.hot=jumpTo(list.id,k,list.hot);draw()}return}
 if(!c){return}
 if(c.k==='text'){const s=E(id),v=V[id];let to=null;
  if(ctl&&'acxvzy'.includes(k.toLowerCase())&&k.length===1){if('cxv'.includes(k.toLowerCase())){done();k.toLowerCase()==='v'?paste(id):(copy(id,k.toLowerCase()==='x'),draw());return}done();if(k.toLowerCase()==='a'){s.a=0;s.c=v.length;last='Ctrl+A marks this field only, not the page'}else if(k.toLowerCase()==='z'&&!sh){undo(id,'undo','redo');last='Undo'}else{undo(id,'redo','undo');last='Redo'}draw();return}
  if(k==='ArrowLeft')to=ctl?word(v,s.c,-1):!sh&&s.a!==s.c?range(id)[0]:Math.max(0,s.c-1);
  else if(k==='ArrowRight')to=ctl?word(v,s.c,1):!sh&&s.a!==s.c?range(id)[1]:Math.min(v.length,s.c+1);
  else if(k==='Home')to=c.area&&!ctl?v.lastIndexOf('\n',s.c-1)+1:0;else if(k==='End'){const n=v.indexOf('\n',s.c);to=c.area&&!ctl&&n>=0?n:v.length}
  else if((k==='ArrowUp'||k==='ArrowDown')&&!ctl){if(c.area){const b=pa.querySelector('.caret').getBoundingClientRect(),h=20*zoom,f=pa.querySelector('.f.foc').getBoundingClientRect(),y=b.top+b.height/2+(k==='ArrowUp'?-h:h);to=y<f.top?0:y>f.bottom?v.length:hit(id,b.left,y)}else to=k==='ArrowUp'?0:v.length}
  if(to!==null&&!e.altKey){done();s.c=to;if(!sh)s.a=to;s.kind='';drawPage();return}
  if(k==='Backspace'||k==='Delete'){done();if(s.a===s.c)s.a=k==='Delete'?(ctl?word(v,s.c,1):Math.min(v.length,s.c+1)):(ctl?word(v,s.c,-1):Math.max(0,s.c-1));change(id,'','delete');drawPage();return}
  if(k==='Enter'){done();if(c.area){change(id,'\n','line');drawPage()}else sendByEnter();return}
  if(k.length===1&&(!ctl||e.altKey)){done();change(id,k,'type');last=variant==='C'?'Windows’ edit box took the key; the page does not know yet':'The browser passed the letter to the page, which drew it';drawPage()}return}
 if(ctl)return;
 if(c.k==='radio'&&/^Arrow/.test(k)){done();const n=c.o.length;c.at=(c.at+(k==='ArrowDown'||k==='ArrowRight'?1:n-1))%n;V[id]=c.at;kb=true;last=c.n+': '+c.o[c.at];draw();return}
 if(c.k==='select'){if(k===' '||k==='Enter'||k==='F4'||e.altKey&&k==='ArrowDown'){done();openList(id);return}const d={ArrowDown:1,ArrowRight:1,ArrowUp:-1,ArrowLeft:-1}[k];
  if(d){done();V[id]=Math.max(0,Math.min(c.o.length-1,V[id]+d));draw();return}if(k.length===1){done();V[id]=jumpTo(id,k,V[id]);draw();return}}
 if(k===' '){done();if(c.k==='radio'){V[id]=c.at;draw()}else if(c.k!=='link'){if(!e.repeat){down=id;draw()}}return}
 if(k==='Enter'){done();if(c.k==='button'||c.k==='link')press(id);else if(c.k!=='select')sendByEnter()}});
pa.addEventListener('keyup',e=>{if(e.key===' '&&down){const id=down;down=null;press(id)}});
addEventListener('keydown',e=>{if(e.key==='F7'){e.preventDefault();pa.focus()}if(e.key==='Escape'&&question)answerAsk(false)});

// ---- Right-click in a field: the browser's menu in every variant
let pm=null;const closePm=()=>{pm?.remove();pm=null};addEventListener('mousedown',e=>{if(pm&&!pm.contains(e.target))closePm()},true);
pa.addEventListener('contextmenu',e=>{e.preventDefault();closePm();if(!foc||C[foc].k!=='text'||question)return;const id=foc,s=E(id),m=chosen(id)&&!C[id].pw,f=g=>async()=>{closePm();await g();pa.focus();draw()};
 const items=[['Undo','Ctrl+Z',s.undo.length&&f(()=>undo(id,'undo','redo'))],['Redo','Ctrl+Y',s.redo.length&&f(()=>undo(id,'redo','undo'))],null,['Cut','Ctrl+X',m&&f(()=>copy(id,true))],['Copy','Ctrl+C',m&&f(()=>copy(id))],['Paste','Ctrl+V',f(()=>paste(id))],null,['Select all','Ctrl+A',V[id]&&f(()=>{s.a=0;s.c=V[id].length})]];
 pm=el('div','pm');for(const i of items){if(!i){pm.append(document.createElement('hr'));continue}const b=document.createElement('button');b.innerHTML=i[0]+`<span>${i[1]}</span>`;b.disabled=!i[2];b.onclick=i[2]||null;pm.append(b)}
 document.body.append(pm);pm.style.left=Math.min(e.clientX,innerWidth-230)+'px';pm.style.top=Math.min(e.clientY,innerHeight-50-pm.offsetHeight)+'px'});

// ---- The prototype's bar
const proto=el('div','proto');proto.innerHTML=`<button id="p-prev" aria-label="Previous variant">←</button><span id="pv" style="flex-shrink:0"></span><button id="p-next" aria-label="Next variant">→</button><button id="p-ask"></button><select id="p-sit"><option value="">Show a situation…</option><option value="other">Form to another site</option><option value="again">Reload after sending</option><option value="gone">Back to an answer no longer kept</option><option value="maybe">Connection broke after sending</option><option value="form">Start again</option></select><button id="p-zoom"></button><button id="p-theme">Theme</button><span id="what"></span>`;document.body.append(proto);
const turn=d=>{const k=Object.keys(VARIANTS);variant=k[(k.indexOf(variant)+d+3)%3];list=null;save();draw()},save=()=>{try{history.replaceState(null,'',`?variant=${variant}&ask=${ask}`)}catch{}};
$('p-prev').onclick=()=>turn(-1);$('p-next').onclick=()=>turn(1);$('p-ask').onclick=()=>{ask=ask%3+1;save();draw()};$('p-zoom').onclick=()=>{zoom=zoom===1?1.5:1;draw()};
$('p-theme').onclick=()=>{const k=['dark','black','slate','plum','light'];theme=k[(k.indexOf(theme)+1)%5];draw()};
function situation(s){question=null;list=null;foc=null;clearTimeout(loading);loading=0;V=fresh();ed={};hist=[{page:'form'}];at=0;if(s==='other'){V.pass='hunter2';question={q:'other'}}else if(s!=='form'){hist.push({page:s==='maybe'?'maybe':'answer',sent:{...V},gone:s==='gone'});at=1;if(s==='again')question={q:'again'}}last='Situation: '+s;draw();pa.scrollTop=0;if(question)focusAsk()}
$('p-sit').onchange=e=>{const s=e.target.value;e.target.value='';if(s)situation(s)};
draw();
})();
