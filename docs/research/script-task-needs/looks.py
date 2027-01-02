# python looks.py NAME...: pictures of every try of breaks.mjs beside the page with scripts and the one without. Names the
# tries that look like neither, which the words do not show (colours, pictures, what lies on top).
import sys,json,os
import numpy as np
from PIL import Image
def pic(n,s,i):
    f=f'out/{n}.{s}.{i}.png'
    return np.asarray(Image.open(f).convert('RGB').resize((320,225)),dtype=int) if os.path.exists(f) else None
def far(a,b): return 1.0 if a is None or b is None else float((np.abs(a-b).max(axis=2)>40).mean())
for n in sys.argv[1:]:
    r=json.load(open(f'out/{n}.breaks.json',encoding='utf8')); print('==',n)
    for t,s in r['tries'].items():
        l=[]
        for i in range(s['steps']+1):
            p=pic(n,s['picture'],i); l.append((round(far(p,pic(n,'full',i)),2),round(far(p,pic(n,'off',i)),2)))
        s['looks']=l
        if any(min(x)>0.04 for x in l): print('  ',t[-90:],s['picture'],l)
    json.dump(r,open(f'out/{n}.breaks.json','w'),indent=1)
