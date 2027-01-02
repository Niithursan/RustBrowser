import json,sys,os
from PIL import Image, ImageChops
T=sys.argv[1] if len(sys.argv)>1 else ''
base={}
for l in open(f'abl/result{T}.jsonl',encoding='utf8'):
    r=json.loads(l); s=r['snap']
    if s not in base: base[s]=Image.open(f'abl/{s}{T}.base.png').convert('RGB')
    im=Image.open(r['file']).convert('RGB'); d=ImageChops.difference(base[s],im).convert('L').point(lambda v:255 if v>24 else 0); n=d.histogram()[255]; bb=d.getbbox()
    if not n and not r['moved'] and not r['came'] and not r['went'] and not r['colour'] and '-v' not in sys.argv: continue
    print(f"{s:22}{r['feature']:24} px {100*n/d.size[0]/d.size[1]:6.2f}% {str(bb):24} moved {r['moved']}/{r['total']} side {r['side']} col {r['colour']} dh {r['dh']} dw {r['dw']} came {r['came'][:3]} went {r['went'][:3]} {r['ex'][:2] if r['side'] else ''}")
