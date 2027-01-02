import sys
from PIL import Image
out=sys.argv[1];f=sys.argv[2:];im=[Image.open(x).convert('RGB').resize((640,450)) for x in f]
n=len(im);c=3 if n>2 else n;r=(n+c-1)//c;s=Image.new('RGB',(650*c,460*r),'red')
for i,x in enumerate(im): s.paste(x,(650*(i%c),460*(i//c)))
s.save(out)
