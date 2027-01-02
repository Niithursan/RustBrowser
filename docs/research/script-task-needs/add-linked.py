# Adds the saved copy of the article that Web browser links to, so that following the link and going back can be replayed.
import json,sys,gzip,base64
S=sys.argv[1]+'/pages/wikipedia-linked/'; L=json.load(open('rec/wikiarticle.json',encoding='utf8')); p=json.load(open(S+'page.json',encoding='utf8')); have={e['url'] for e in L}
for f in p['files']:
    if not f.get('file') or f['address'] in have: continue
    b=open(S+'files/'+f['file'],'rb').read(); b=gzip.decompress(b) if b[:2]==b'\x1f\x8b' else b
    L.append(dict(url=f['address'],method='GET',type='Document' if f['address']==p['address'] else 'Other',status=f['status'],headers=dict(f['headers']),body=base64.b64encode(b).decode(),b64=True,size=len(b)))
json.dump(L,open('rec/wikiarticle2.json','w')); print(len(L))
