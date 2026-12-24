#!/usr/bin/env python3
"""Files of every kind for crates/xcf's tests, each with GIMP's own picture of it (made with GIMP 3.2.2).

Not run by the gate, which only reads what it made, crates/xcf/tests/gimp.bin. To make that again, with GIMP 3:
  mkdir /tmp/x /tmp/x/own; GIMP3_DIRECTORY=/tmp/x/own OUT=/tmp/x gimp-console -idf \\
    --batch-interpreter python-fu-eval -b "exec(open('tools/reference/xcf.py').read())" --quit
gimp.bin is a 0, so that it is seen to be no text, and a zlib stream: each file's name, a line; its width, height, and how long the file is, 4 bytes each;
the file; and then all pictures in the same order, RGBA.
"""
import os, struct, traceback, zlib
import gi
gi.require_version('Gimp','3.0'); gi.require_version('Gegl','0.4')
from gi.repository import Gimp, Gegl, Gio
O=os.environ['OUT']; log=open(O+'/log.txt','w'); M=Gimp.LayerMode; FILES=[]; PICTURES=[]
W,H=70,30
def noise(seed):
    v=(seed*0x9E3779B9)&0xffffffff|1
    while True:
        v^=v<<13&0xffffffff; v^=v>>17; v^=v<<5&0xffffffff; yield v>>8&255
def content(w,h,kind,seed):
    # smooth and rough by turns; alpha clear, half and full by places
    n=noise(seed); out=bytearray(); k=3 if w<50 else 1
    for y in range(h):
        for x in range(w):
            a=(x*255//max(w-1,1)+seed*40)%256; b=(y*255//max(h-1,1)+seed*70)%256; c=((x*k//9+y*k//9+seed)%4)*85
            if (x*k//16+y*k//16)%3==0: a,b,c=next(n),next(n),next(n)
            al=[255,0,128,200,64,255,30][(x*k//13+y*k//11*3+seed)%7]
            out+=bytes({'RGBA':(a,b,c,al),'RGB':(a,b,c),'YA':(a,al),'Y':(a,)}[kind])
    return bytes(out)
FMT={'RGBA':"R'G'B'A u8",'RGB':"R'G'B' u8",'YA':"Y'A u8",'Y':"Y' u8"}
def put(d,kind,seed,w=W,h=H):
    b=d.get_buffer(); b.set(Gegl.Rectangle.new(0,0,w,h),FMT[kind],content(w,h,kind,seed)); b.flush(); d.update(0,0,w,h)
def layer(im,name,kind,seed,w=W,h=H,mode=Gimp.LayerMode.NORMAL,op=100.0,parent=None,pos=0,at=(0,0)):
    t={'RGBA':Gimp.ImageType.RGBA_IMAGE,'RGB':Gimp.ImageType.RGB_IMAGE,'YA':Gimp.ImageType.GRAYA_IMAGE,'Y':Gimp.ImageType.GRAY_IMAGE}[kind]
    l=Gimp.Layer.new(im,name,w,h,t,op,mode); im.insert_layer(l,parent,pos); put(l,kind,seed,w,h); l.set_offsets(*at); return l
def save(im,name):
    f=Gio.File.new_for_path(f'{O}/{name}.xcf'); Gimp.file_save(Gimp.RunMode.NONINTERACTIVE,im,f,None)
    d=im.duplicate(); 
    if d.get_base_type()==Gimp.ImageBaseType.INDEXED: d.convert_rgb()
    m=d.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE); m.resize_to_image_size()
    b=m.get_buffer(); raw=b.get(Gegl.Rectangle.new(0,0,d.get_width(),d.get_height()),1.0,"R'G'B'A u8",Gegl.AbyssPolicy.NONE)
    own=open(f.get_path(),'rb').read(); FILES.append(name.encode()+b'\n'+struct.pack('>3I',d.get_width(),d.get_height(),len(own))+own); PICTURES.append(raw); d.delete(); im.delete(); log.write(name+'\n'); log.flush()
def new(base=Gimp.ImageBaseType.RGB,prec=Gimp.Precision.U8_NON_LINEAR,w=W,h=H): return Gimp.Image.new_with_precision(w,h,base,prec)
def do(f,*a):
    try: f(*a)
    except Exception: log.write('FAILED '+str(a)+'\n'+traceback.format_exc()); log.flush()
def types():
    for k,b in (('RGB','RGB'),('RGBA','RGB'),('Y','GRAY'),('YA','GRAY')):
        im=new(getattr(Gimp.ImageBaseType,b)); layer(im,'a',k,1); save(im,'type-'+k.lower())
    for k in ('RGB','RGBA'):
        im=new(); layer(im,'a',k,2); im.convert_indexed(Gimp.ConvertDitherType.NONE,Gimp.ConvertPaletteType.GENERATE,30,False,False,''); save(im,'type-indexed-'+k.lower())
def precisions():
    for p in ('U8','U16','U32','HALF','FLOAT','DOUBLE'):
        for s in ('LINEAR','NON_LINEAR','PERCEPTUAL'):
            im=new(prec=getattr(Gimp.Precision,p+'_'+s),w=70,h=10); layer(im,'a','RGBA',3,70,10); layer(im,'b','RGBA',4,70,10,op=60.0); save(im,f'depth-{p}-{s}'.lower())
    im=new(Gimp.ImageBaseType.GRAY,Gimp.Precision.FLOAT_LINEAR,70,10); layer(im,'a','YA',3,70,10); save(im,'depth-grey-float')
def modes():
    for v in sorted({int(getattr(Gimp.LayerMode,n)) for n in dir(Gimp.LayerMode) if n.isupper()}):
        m=Gimp.LayerMode(v)
        if v<0 or v==61: continue
        def one():
            im=new(w=24,h=20); layer(im,'under','RGBA',5,24,20); layer(im,'over','RGBA',6,24,20,mode=m,op=80.0); save(im,f'mode-{v:02}-{m.value_nick}')
        do(one)
def shape():
    im=new(); layer(im,'a','RGB',7); layer(im,'b','RGBA',8,50,20,op=50.0,at=(-13,15)); layer(im,'c','RGBA',9,30,50,at=(50,-15)); l=layer(im,'hidden','RGB',1); l.set_visible(False); save(im,'offsets')
    def mask(l,seed,apply=True):
        m=l.create_mask(Gimp.AddMaskType.WHITE); l.add_mask(m); b=m.get_buffer(); w,h=l.get_width(),l.get_height(); b.set(Gegl.Rectangle.new(0,0,w,h),"Y' u8",content(w,h,'Y',seed)); b.flush(); m.update(0,0,w,h); l.set_apply_mask(apply)
    im=new(); layer(im,'a','RGB',7); mask(layer(im,'b','RGB',8),3); mask(layer(im,'c','RGBA',9,40,40,at=(30,10)),4,False); save(im,'masks')
    def group(im,name,parent=None,mode=Gimp.LayerMode.NORMAL,op=100.0):
        g=Gimp.GroupLayer.new(im,name); im.insert_layer(g,parent,0); g.set_mode(mode); g.set_opacity(op); return g
    im=new(); layer(im,'a','RGB',1); g=group(im,'g',op=70.0); layer(im,'b','RGBA',2,parent=g); layer(im,'c','RGBA',3,50,50,parent=g,mode=Gimp.LayerMode.MULTIPLY,at=(20,10)); g2=group(im,'h',g,Gimp.LayerMode.SCREEN,90.0); layer(im,'d','RGBA',4,40,60,parent=g2,at=(5,5)); layer(im,'top','RGBA',5,20,20,at=(60,40)); save(im,'groups')
    im=new(); layer(im,'a','RGBA',1); g=group(im,'g',mode=Gimp.LayerMode.PASS_THROUGH); layer(im,'b','RGBA',2,parent=g,mode=Gimp.LayerMode.MULTIPLY); layer(im,'c','RGBA',3,parent=g,op=50.0); save(im,'pass-through')
    im=new(); layer(im,'a','RGBA',1); g=group(im,'g',mode=Gimp.LayerMode.PASS_THROUGH,op=60.0); layer(im,'b','RGBA',2,parent=g,mode=Gimp.LayerMode.MULTIPLY); layer(im,'c','RGBA',3,parent=g); save(im,'pass-through-faint')
    im=new(); layer(im,'a','RGB',1); g=group(im,'g'); layer(im,'b','RGBA',2,parent=g); mask(g,5); save(im,'group-mask')
    for n in ('UNION','CLIP_TO_BACKDROP','CLIP_TO_LAYER','INTERSECTION'):
        im=new(w=24,h=20); layer(im,'a','RGBA',5,24,20); l=layer(im,'b','RGBA',6,24,20,op=80.0); l.set_composite_mode(getattr(Gimp.LayerCompositeMode,n)); save(im,'composite-'+n.lower())
        im=new(w=24,h=20); layer(im,'a','RGBA',5,24,20); l=layer(im,'b','RGBA',6,24,20,op=80.0,mode=Gimp.LayerMode.MULTIPLY); l.set_composite_mode(getattr(Gimp.LayerCompositeMode,n)); save(im,'composite-multiply-'+n.lower())
    im=new(Gimp.ImageBaseType.GRAY); layer(im,'a','Y',1); layer(im,'b','YA',2,op=50.0,mode=Gimp.LayerMode.OVERLAY); save(im,'grey-layers')
    im=new(); layer(im,'a','RGBA',2,30,30,at=(40,20)); save(im,'nothing-around')
def group(im,name,parent=None,mode=Gimp.LayerMode.NORMAL,op=100.0):
    g=Gimp.GroupLayer.new(im,name); im.insert_layer(g,parent,0); g.set_mode(mode); g.set_opacity(op); return g
def mask(l,seed):
    m=l.create_mask(Gimp.AddMaskType.WHITE); l.add_mask(m); b=m.get_buffer(); w,h=l.get_width(),l.get_height(); b.set(Gegl.Rectangle.new(0,0,w,h),"Y' u8",content(w,h,'Y',seed)); b.flush(); m.update(0,0,w,h); l.set_apply_mask(True)
M=Gimp.LayerMode
def bottom():
    for n in ('MULTIPLY','MULTIPLY_LEGACY','LCH_HUE','DISSOLVE','ERASE','COLOR_ERASE','MERGE','SPLIT'):
        im=new(); layer(im,'a','RGBA',1,mode=getattr(M,n)); layer(im,'b','RGBA',2,op=50.0); save(im,'bottom-'+n.lower())
        im=new(); layer(im,'under','RGBA',4); g=group(im,'g',op=80.0); layer(im,'a','RGBA',1,60,50,mode=getattr(M,n),parent=g,at=(10,10)); layer(im,'b','RGBA',2,op=50.0,parent=g); save(im,'bottom-in-group-'+n.lower())
def odd():
    im=new(w=120,h=90); layer(im,'a','RGB',1,120,90); layer(im,'b','RGBA',2,110,80,at=(-30,-25),op=70.0); layer(im,'c','YA' if False else 'RGBA',3,70,50,at=(60,50),mode=M.OVERLAY); save(im,'many-tiles')
    im=new(prec=Gimp.Precision.FLOAT_LINEAR,w=80,h=40); layer(im,'a','RGB',1,80,40); layer(im,'b','RGBA',2,70,36,at=(9,5),mode=M.SOFTLIGHT); save(im,'many-tiles-float')
    im=new(); layer(im,'a','RGBA',1); g=group(im,'g',mode=M.MULTIPLY,op=80.0); layer(im,'b','RGBA',2,parent=g); h=group(im,'empty'); save(im,'group-mode')
    im=new(); layer(im,'a','RGBA',1); g=group(im,'g'); layer(im,'b','RGBA',2,parent=g); g.set_visible(False); save(im,'hidden-group')
def odd2():
    im=new(); layer(im,'a','RGBA',1); g=group(im,'g',mode=M.PASS_THROUGH,op=70.0); layer(im,'b','RGBA',2,60,50,parent=g,mode=M.SCREEN,at=(10,10)); mask(g,5); save(im,'pass-through-mask')
def odd3():
    im=new(); layer(im,'a','RGBA',1); o=group(im,'o',op=80.0); layer(im,'z','RGBA',6,parent=o); g=group(im,'g',o,M.PASS_THROUGH); layer(im,'b','RGBA',2,parent=g,mode=M.MULTIPLY); save(im,'pass-through-in-group')
def odd4():
    im=new(); layer(im,'h','RGBA',5).set_visible(False); layer(im,'a','RGBA',1,60,50,mode=M.MULTIPLY); layer(im,'b','RGBA',2,op=50.0,mode=M.SCREEN); save(im,'hidden-under-multiply')
def odd5():
    im=new(); layer(im,'e','RGBA',5,op=0.0); layer(im,'a','RGBA',1,60,50,mode=M.MULTIPLY); save(im,'faint-under-multiply')
def odd6():
    im=new(); g=group(im,'g',mode=M.PASS_THROUGH,op=80.0); layer(im,'a','RGBA',1,60,50,mode=M.MULTIPLY,parent=g); layer(im,'b','RGBA',2,op=50.0,parent=g,mode=M.MULTIPLY); save(im,'bottom-pass-through')
def odd7():
    im=new(); layer(im,'u','RGBA',4); g=group(im,'g',mode=M.PASS_THROUGH); layer(im,'a','RGBA',1,60,50,mode=M.MULTIPLY_LEGACY,parent=g); save(im,'pass-through-legacy')
def odd8():
    im=new(); g=group(im,'empty'); layer(im,'a','RGBA',1,60,50,mode=M.MULTIPLY); save(im,'empty-group-under-multiply')
def odd9():
    im=new(); l=layer(im,'a','RGBA',1,60,50,mode=M.MULTIPLY,op=60.0); l.set_composite_mode(Gimp.LayerCompositeMode.INTERSECTION); layer(im,'b','RGBA',2,op=50.0); save(im,'bottom-multiply-intersection')
def odd10():
    im=new(); layer(im,'a','RGBA',1,op=60.0); g=group(im,'g',mode=M.MULTIPLY,op=60.0); layer(im,'b','RGBA',2,70,60,parent=g,mode=M.DODGE,at=(7,3)); layer(im,'c','RGBA',3,parent=g,op=50.0,mode=M.BURN_LEGACY); mask(g,3); save(im,'group-all')

def edges():
    # Every colour of nothing, half and all on every other, in every mode: where something is divided by nothing.
    three=[(a,b,c,255) for a in (0,128,255) for b in (0,128,255) for c in (0,128,255)]
    def flat(im,name,pick,mode=M.NORMAL):
        l=Gimp.Layer.new(im,name,27,27,Gimp.ImageType.RGBA_IMAGE,100.0,mode); im.insert_layer(l,None,0); b=l.get_buffer()
        b.set(Gegl.Rectangle.new(0,0,27,27),FMT['RGBA'],b''.join(bytes(three[pick(x,y)]) for y in range(27) for x in range(27))); b.flush(); l.update(0,0,27,27)
    for v in sorted({int(getattr(M,n)) for n in dir(M) if n.isupper()}):
        if v<0 or v==61: continue
        im=new(w=27,h=27); flat(im,'under',lambda x,y:x); flat(im,'over',lambda x,y:y,M(v)); save(im,f'edge-{v:02}-{M(v).value_nick}')
def spaces():
    S=Gimp.LayerColorSpace
    for m in ('NORMAL','MULTIPLY','LCH_COLOR','SCREEN'):
        for b in ('RGB_LINEAR','RGB_NON_LINEAR','RGB_PERCEPTUAL'):
            for c in ('RGB_LINEAR','RGB_NON_LINEAR'):
                for k in ('UNION','CLIP_TO_LAYER'):
                    im=new(w=24,h=20); layer(im,'a','RGBA',5,24,20); l=layer(im,'b','RGBA',6,24,20,op=80.0,mode=getattr(M,m)); l.set_blend_space(getattr(S,b)); l.set_composite_space(getattr(S,c)); l.set_composite_mode(getattr(Gimp.LayerCompositeMode,k)); save(im,f'space-{m}-{b}-{c}-{k}'.lower())
for f in (types,precisions,modes,shape,bottom,odd,odd2,odd3,odd4,odd5,odd6,odd7,odd8,odd9,odd10,edges,spaces): do(f)
open(O+'/gimp.bin','wb').write(b'\0'+zlib.compress(b''.join(FILES+PICTURES),9))
log.write('done\n'); log.close()
