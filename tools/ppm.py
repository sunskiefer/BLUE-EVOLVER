import sys,glob; from PIL import Image
f=sorted(glob.glob(sys.argv[1]+'/*.ppm')); n=int(sys.argv[3]); s=int(sys.argv[4]); f=f[s:s+n]
im=Image.new('RGB',(1608,398*((len(f)+1)//2)),'#777')
for i,p in enumerate(f): im.paste(Image.open(p).resize((800,392),Image.LANCZOS),(i%2*808,i//2*398))
im.save(sys.argv[2])
