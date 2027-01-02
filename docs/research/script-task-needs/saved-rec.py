# Saved pages (the private clone, read only) as recordings for the replayer. They stay in rec/, which is never committed.
import re,sys,json,os,gzip,base64
S=sys.argv[1]+'/pages/'
def rec(names,extra=()):
    log=[]
    for n in names:
        p=json.load(open(S+n+'/page.json',encoding='utf8'))
        for f in p['files']:
            if not f.get('file'): continue
            b=open(S+n+'/files/'+f['file'],'rb').read()
            if b[:2]==b'\x1f\x8b': b=gzip.decompress(b)
            ct=dict((k.lower(),v) for k,v in f['headers']).get('content-type','')
            log.append(dict(url=f['address'],method='GET',type='Document' if f['address']==p['address'] else 'Script' if 'javascript' in ct else 'Other',status=f['status'],headers=dict(f['headers']),body=base64.b64encode(b).decode(),b64=True,size=len(b)))
    return log+list(extra)
hn=[dict(e,url=re.sub(r'\?.*','?VkUQE0XTkPoMv1wmNxaO',e['url'])) for e in json.load(open('rec/hn.json',encoding='utf8')) if 'hn.js' in e['url']][:1]
for k,v,x in [('hnread',['hacker-news-front','hacker-news-item','hacker-news-next'],hn),('cnn',['cnn-front','cnn-article'],()),('gutenberg',['gutenberg-front','gutenberg-details','gutenberg-frankenstein'],())]:
    l=rec(v,x); json.dump(l,open('rec/'+k+'.json','w')); print(k,len(l),[e['url'] for e in l if e['type']=='Document'],[e['url'] for e in l if e['type']=='Script'])
