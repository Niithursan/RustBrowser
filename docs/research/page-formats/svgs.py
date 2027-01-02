import json,re,collections,urllib.parse,base64,sys
from xml.etree import ElementTree as E
sys.stdout.reconfigure(encoding='utf8')
d=json.load(open('icons.json',encoding='utf8')); files={}
import glob,os
for i in glob.glob('rec/*/index.json'):
    j=json.load(open(i,encoding='utf8')); D=os.path.dirname(i)
    for l in j['log']:
        if l.get('file') and l.get('status')==200:
            files[l['url'].split('#')[0]]=(D+'/'+str(l['file']),(l.get('ct') or l.get('mime') or ''))
M3=re.compile(r'^(arch|ddg|debian|gov-uk|govuk-(?!on)|hacker|hn|lwn|wikipedia)')
def site(s): return re.split(r'-',s)[0].replace('gov','GOV') if not s.startswith('wiki') else 'wikipedia'
pool={} # text -> (ways, sites, m3)
unknown=collections.Counter()
def add(t,way,s): 
    p=pool.setdefault(t,(set(),set(),[False])); p[0].add(way); p[1].add(site(s)); p[2][0]|=bool(M3.match(s))
def fetch(u):
    if u.startswith('data:'):
        m=re.match(r'data:image/svg\+xml([^,]*),(.*)',u,re.S)
        if not m: return None
        return base64.b64decode(m[2]).decode() if 'base64' in m[1] else urllib.parse.unquote(m[2])
    f=files.get(u.split('#')[0])
    if f and 'svg' in f[1]: return open(f[0],encoding='utf8',errors='replace').read()
    if (f is None or not os.path.getsize(f[0])) and '.svg' in u and not u.split('?')[0].endswith(('.png','.webp')): unknown[u[:110]]+=1
for s,a in d.items():
    for t in a['svgs']: add(t,'inline',s)
    for u in a['pics']:
        t=fetch(u); t and add(t,'img',s)
    for b in a['bg']:
        k,u=b.split(' ',1); t=fetch(u); t and add(t,k.replace('Image','')+(' data' if u.startswith('data:') else ''),s)
els=collections.defaultdict(set);ats=collections.defaultdict(set);cmd=collections.defaultdict(set);bad=[];stat=collections.Counter(); big=[]
for which in (True,False):
    print('=== M3' if which else '=== only M4 pages')
    els.clear();ats.clear();cmd.clear();stat.clear();sizes=[]
    for t,(ways,sites,m3) in pool.items():
        if m3[0]!=which: continue
        for w in ways: stat[w]+=1
        sizes.append((len(t),sorted(sites)[0],sorted(ways)[0]))
        try: r=E.fromstring(re.sub(r'<!DOCTYPE[^\[>]*(\[.*?\])?\s*>','',t,flags=re.S).strip())
        except Exception as e: bad.append((str(e),t[:120],sorted(sites))); continue
        n=0
        for e in r.iter():
            if not isinstance(e.tag,str): continue
            n+=1; tag=re.sub(r'\{.*\}','',e.tag); key=(sorted(sites)[0],hash(t)); els[tag].add(key)
            for a,v in e.attrib.items():
                a=re.sub(r'\{.*\}','',a); ats[a].add(key)
                if a=='style':
                    for p in v.split(';'):
                        if ':' in p: ats['style:'+p.split(':')[0].strip()].add(key)
                if a=='d':
                    for c in re.sub(r'(?<=\d)e[-+]?\d','',v): 
                        if c.isalpha(): cmd[c].add(key)
                if a=='transform' : 
                    for f in re.findall(r'(\w+)\(',v): ats['transform:'+f].add(key)
                if v.strip()=='currentColor': ats['=currentColor'].add(key)
                if 'url(' in v: ats['=url()'].add(key)
    print('count',len(sizes),dict(stat)); print('largest',sorted(sizes)[-6:]); 
    f=lambda D:', '.join(f"{k} {len(v)}({'/'.join(sorted({x[0][:9] for x in v}))[:60]})" for k,v in sorted(D.items(),key=lambda x:-len(x[1])))
    print('EL',f(els)); print('AT',f({k:v for k,v in ats.items()})); print('CMD',f({k:v for k,v in cmd.items()})[:1500])
print('bad',bad[:6]); print('UNKNOWN',list(unknown)[:30])
print('---special')
for t,(ways,sites,m3) in pool.items():
    k=[x for x in ('<mask','<clipPath','<text','<image','<use','Gradient','<style','<filter','<polygon','stroke-dasharray','preserveAspect','<symbol','<foreignObject','<script','<animate','pattern') if x in t]
    r=re.search(r'<svg[^>]*>',t,re.S)[0]; nosize=not re.search(r'\swidth=',r)
    if k or nosize: print(len(t),sorted(ways),sorted(sites),m3[0],k,'NOWIDTH' if nosize else '', r[:0])
