import re,sys,glob,os,gzip,json
# Script tags of the saved pages that only a person may open; never the pages of LWN.
for d in sorted(glob.glob(sys.argv[1]+'/pages/*')):
    n=os.path.basename(d)
    if not re.match('cnn|gutenberg|danluu|rust-blog|hacker',n): continue
    best=None
    for f in glob.glob(d+'/**/*',recursive=True):
        if os.path.isfile(f):
            b=open(f,'rb').read()
            if b[:2]==b'\x1f\x8b': b=gzip.decompress(b)
            if re.match(rb'\s*(<\?xml[^>]*>\s*)?<(!doctype html|html)',b,re.I): best=b.decode('utf8','replace') if best is None or len(b)>len(best) else best
    if best is None: print(n,'no html');continue
    print('==',n,len(best))
    for a,c in re.findall(r'<script\b([^>]*)>([\s\S]*?)</script',best,re.I): print('  script',a.strip()[:230],'| inline',len(c))
    h=re.findall(r'\son([a-z]+)\s*=\s*["\']([^"\']{0,120})',best); print('  handlers',len(h),h[:5],'noscript',len(re.findall('<noscript',best,re.I)))
