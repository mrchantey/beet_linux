# cells.py <screen.png|ppm> <screens.json> <name> <x0> <y0> <cw> <ch>: whether each character of a
# reference screen is one bitmap in the picture, and each bitmap one character
import sys,json,re
from PIL import Image
pic,ref,name=sys.argv[1:4]; x0,y0,cw,ch=map(int,sys.argv[4:8])
im=Image.open(pic).convert('RGB'); rows=[s for s in json.load(open(ref)) if s['name']==name][0]['rows']
sgr=re.compile(r'\x1b\[([0-9;]*)m'); seen={}; back={}; bad=0; n=0; style=''
for r,row in enumerate(rows):
    cells=[];pos=0
    while pos<len(row):
        m=sgr.match(row,pos)
        if m: style='' if m.group(1) in('','0') else style+';'+m.group(1); style=style.replace(';0;',';'); pos=m.end(); continue
        cells.append((row[pos],style)); pos+=1
    cells+=[(' ','')]*(80-len(cells))
    for c,(char,st) in enumerate(cells[:80]):
        box=im.crop((x0+c*cw,y0+r*ch,x0+(c+1)*cw,y0+(r+1)*ch)).tobytes(); key=(char,st); n+=1
        if seen.setdefault(key,box)!=box or (back.setdefault(box,key)!=key and not(char==' ' and back[box][0]==' ')): bad+=1; print('differs',r,c,repr(char),st,back.get(box))if bad<15 else 0
print(name,n,'cells',len(seen),'characters by style',bad,'differ')
