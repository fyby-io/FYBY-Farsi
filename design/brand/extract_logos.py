"""Extract and verify FYBY brand assets directly from the two supplied source rasters.

Usage: python extract_logos.py --main-input image-1.jpg --symbol-input image-2.png --out output-dir
Requires Pillow, NumPy and SciPy. Input RGB is never synthesized. The mask for the
first image is traced at source resolution. Coordinates are relative to its central
crop (900, 250). The symbol mask fills the outlines of three independently selected
pieces; its dark interior remains opaque. All derivatives descend from these masters.
"""
import argparse
from pathlib import Path
import hashlib,json
import numpy as np
from scipy import ndimage
from scipy.interpolate import PchipInterpolator
from PIL import Image,ImageDraw,ImageOps
from PIL.PngImagePlugin import PngInfo

BASE=(900,250,1920,1290)
# Clockwise runs; separate runs preserve the original acute and inside corners.
RUNS=[
[(982,35),(984,35)],
[(984,35),(984,83),(984,133),(982,159),(978,182),(971,207),(962,231),(950,253),(936,274),(920,291),(900,308),(877,322),(853,333),(843,337)],
[(843,337),(852,346),(861,359),(868,374),(874,390),(880,411),(886,430),(893,446),(901,459),(912,472),(927,485)],
[(927,485),(914,493),(903,506),(894,522),(886,543),(880,563),(874,584),(867,601),(858,616),(847,629),(833,640),(816,648),(798,652),(778,654),(758,651)],
[(758,651),(756,668),(751,685),(743,700),(731,716),(715,728),(697,737),(677,744),(658,748),(640,749)],
[(640,749),(637,761),(631,776),(620,791),(607,803),(588,817),(568,828),(550,838),(532,849),(514,862),(500,877),(489,893),(476,912)],
[(476,912),(466,894),(454,877),(440,865),(431,858)],
[(431,858),(426,879),(417,902),(405,925),(386,948),(366,967),(341,983),(313,996),(281,1006),(248,1012),(219,1014),(161,1014),(105,1013),(57,1013)],
[(57,1013),(57,963),(57,912),(57,865),(60,841),(66,815),(77,790),(91,766),(110,746),(130,729),(153,716),(177,705),(195,700),(206,698)],
[(206,698),(199,684),(194,668),(192,651)],
[(192,651),(177,654),(157,655),(138,652),(121,646),(105,637),(92,624),(83,609),(75,590),(68,567),(61,544),(54,524),(46,507),(36,495),(23,486)],
[(23,486),(36,477),(48,463),(57,448),(65,429),(72,407),(78,387),(84,371),(91,357),(98,348)],
[(98,348),(54,348)],
[(54,348),(54,306),(54,261),(54,216),(55,189),(59,165),(66,140),(77,116),(92,95),(109,77),(130,62),(153,51),(178,43),(205,38),(235,36),(287,36),(420,36),(560,36),(709,36),(827,35),(982,35)]]
# Per-run native-pixel normal offsets locate the outside of the outermost gold
# stitch. These control samples were measured on source-perpendicular scanlines.
OFFSETS={
1: [(0,-.1),(.25,-.1),(.50,-2.7),(.75,-4.4),(.95,-4.3),(1,-3.4)],
2: [(0,.5),(.05,-.2),(.25,1.5),(.5,1.9),(.75,.1),(.95,.5),(1,-.4)],
3: [(0,-.3),(.05,2),(.25,3.1),(.5,.65),(.75,.2),(.95,-2),(1,-1)],
4: [(0,1),(.05,1.8),(.25,.1),(.5,.1),(.75,.5),(.95,-.5),(1,-.5)],
5: [(0,.1),(.05,.1),(.25,-1.8),(.5,-.8),(.75,.25),(.95,-1),(1,-.6)],
6: [(0,-.7),(.35,.2),(.65,.1),(1,-.8)],
7: [(0,-.1),(.05,1.7),(.25,.5),(.5,-1.5),(.67,-5.1),(.75,-6.5),(.95,-6.1),(1,-5.8)],
8: [(0,-2.2),(.05,-2.4),(.25,-2.5),(.5,-.3),(.75,1.8),(.95,-.25),(1,-.5)],
9: [(0,.3),(.5,.1),(1,-.9)],
10:[(0,-.8),(.05,-.9),(.25,-3),(.5,-2.4),(.75,-.3),(.95,.6),(1,-.1)],
11:[(0,.0),(.05,.6),(.25,.7),(.5,.9),(.75,1.3),(.95,-.3),(1,.3)],
12:[(0,-4.25),(1,-4.25)],
13:[(0,-2.5),(.025,-2),(.085,-3),(.14,-2.5),(.19,-6.3),(.23,-7.5),(.26,-7),(.29,-7.3),(.32,-5.8),(.35,-2),(.4,-1.25),(.49,-1.2),(.65,-1.1),(.85,-1.8),(.975,-1.2),(1,-1.3)]}

def curve_points():
 parts=[]
 for index,run in enumerate(RUNS):
  if index==0: continue
  data=np.array(run,dtype=float)
  if index==13: data[-1]=RUNS[1][0]
  distance=np.r_[0,np.cumsum(np.linalg.norm(np.diff(data,axis=0),axis=1))]
  t=np.linspace(0,distance[-1],max(3,int(np.ceil(distance[-1]*2))))
  spline=PchipInterpolator(distance,data,axis=0)
  pts=spline(t)
  vel=np.gradient(pts,axis=0)
  tangent=vel/np.linalg.norm(vel,axis=1,keepdims=True)
  normal=tangent[:,::-1].copy()
  normal[:,1]*=-1
  spec=np.array(OFFSETS[index])
  offset=PchipInterpolator(spec[:,0],spec[:,1])(t/distance[-1])
  pts+=offset[:,None]*normal
  parts.append((pts,tangent[0],tangent[-1]))
 # Join offset lines at their physical corner intersections.
 for i,(pt,start,end) in enumerate(parts):
  nxt,st2,_=parts[(i+1)%len(parts)]
  matrix=np.column_stack((end,-st2))
  if abs(np.linalg.det(matrix))>.12:
   step=np.linalg.solve(matrix,nxt[0]-pt[-1])
   joint=pt[-1]+end*step[0]
   if np.linalg.norm(joint-pt[-1])>12 or np.linalg.norm(joint-nxt[0])>12:
    joint=(pt[-1]+nxt[0])/2
  else: joint=(pt[-1]+nxt[0])/2
  # Ease the intersection correction locally along each end. This avoids
  # doubling back at a concave corner when the parallel line is shortened.
  for path,startside in [(pt,False),(nxt,True)]:
   ordered=path if startside else path[::-1]
   d=np.r_[0,np.cumsum(np.linalg.norm(np.diff(ordered,axis=0),axis=1))]
   weight=np.maximum(0,1-d/12)**2
   ordered += weight[:,None]*(joint-ordered[0])
 return np.concatenate([pts[:-1] for pts,_,_ in parts])

def main_alpha():
 s=8
 pts=curve_points()
 # Image coordinates refer to center samples. The offset aligns the 8x raster grid.
 p=[(round((x+.5)*s),round((y+.5)*s)) for x,y in pts]
 high=Image.new('L',((BASE[2]-BASE[0])*s,(BASE[3]-BASE[1])*s))
 ImageDraw.Draw(high).polygon(p,fill=255)
 return high.resize((BASE[2]-BASE[0],BASE[3]-BASE[1]),Image.Resampling.BOX),pts

def symbol_alpha(im):
 rgb=np.asarray(im).astype(np.float32)
 r,g,b=rgb[:,:,0],rgb[:,:,1],rgb[:,:,2]
 warm=(r>33)&((r-g)>4)&((r-b)>13)
 closed=ndimage.binary_closing(warm,structure=ndimage.iterate_structure(ndimage.generate_binary_structure(2,1),3))
 filled=ndimage.binary_fill_holes(closed)
 labels,n=ndimage.label(filled)
 objects=np.bincount(labels.ravel());objects[0]=0
 selected=np.argsort(objects)[-3:]
 whole=np.isin(labels,selected)
 # Soft coverage at the outermost stitch; the interior is binary full opacity.
 inside=ndimage.distance_transform_edt(whole)
 outside=ndimage.distance_transform_edt(~whole)
 signed=inside-outside
 alpha=np.clip(ndimage.gaussian_filter(signed,1.05)*.8+.5,0.,1.)
 return Image.fromarray(np.uint8(np.round(alpha*255)))

def masked(rgb,alpha):
 result=Image.fromarray(np.where(np.asarray(alpha)[:,:,None]>0,np.asarray(rgb),0).astype(np.uint8)).convert('RGBA')
 result.putalpha(alpha)
 box=alpha.getbbox()
 result=result.crop(box)
 return result,box

def proof_backgrounds(p,assets):
 rendered=[]
 for name,mark in assets:
  row=[]
  for name_bg,value in [('black','#070709'),('white','#FFFFFF'),('teal','#398D89'),('checker',None)]:
   width,height=mark.width+28,mark.height+28
   if value is None:
    yy,xx=np.indices((height,width))
    grid=((xx//18+yy//18)%2)==1
    rgb=np.where(grid[:,:,None],np.array([152,153,158]),np.array([210,211,214]))
    background=Image.fromarray(rgb.astype('uint8'))
   else:
    background=Image.new('RGB',(width,height),value)
   background.paste(mark,(14,14),mark)
   background.save(p/'proof'/(name+'-'+name_bg+'.png'),compress_level=6)
   thumb=background.copy();thumb.thumbnail((265,265),Image.Resampling.LANCZOS)
   row.append(thumb)
  rendered.append(row)
 board=Image.new('RGB',(1182,672),'#161416')
 painter=ImageDraw.Draw(board)
 try:
  from PIL import ImageFont
  heading=ImageFont.truetype('C:/Windows/Fonts/georgia.ttf',28)
  label=ImageFont.truetype('C:/Windows/Fonts/segoeui.ttf',16)
 except OSError: heading=label=None
 painter.text((24,12),'FYBY Farsi  /  source isolation',font=heading,fill='#F5E9D7')
 for i,t in enumerate(['Ink','Paper','Teal','Transparency']):
  painter.text((27+i*291,56),t,font=label,fill='#D4C3AD')
 for i,row in enumerate(rendered):
  for j,im in enumerate(row):
   x=24+j*291+(266-im.width)//2;y=82+i*289+(266-im.height)//2
   board.paste(im,(x,y))
 board.save(p/'proof'/'brand-comparison.jpg',quality=95,subsampling=0)

def cutout_proof(p,a,main_mark,main_box,symbol,sym_box):
 try:
  from PIL import ImageFont
  title=ImageFont.truetype('C:/Windows/Fonts/georgia.ttf',30)
  head=ImageFont.truetype('C:/Windows/Fonts/segoeui.ttf',20)
  small=ImageFont.truetype('C:/Windows/Fonts/segoeui.ttf',16)
 except OSError: title=head=small=None
 proof=Image.new('RGB',(1392,796),'#171619')
 d=ImageDraw.Draw(proof)
 d.text((26,18),'FYBY Farsi   /   Original artwork extraction',font=title,fill='#F4E9D8')
 columns=[(26,338,'Original source'),(391,292,'Isolated mark'),(708,302,'Source edge'),(1039,327,'Extracted edge · 2×')]
 for x,w,t in columns: d.text((x,76),t,font=small,fill='#C7AE8B')
 def checker(size):
  y,x=np.indices((size[1],size[0]))
  v=np.where(((x//12+y//12)%2)[:,:,None],np.array([151,153,158]),np.array([217,216,211]))
  return Image.fromarray(v.astype('uint8'))
 def place(box,im,bg):
  x,y,w,h=box
  img=bg if isinstance(bg,Image.Image) else Image.new('RGB',(w,h),bg)
  icon=im.copy()
  icon.thumbnail((w,h),Image.Resampling.LANCZOS)
  img.paste(icon,((w-icon.width)//2,(h-icon.height)//2),icon if icon.mode=='RGBA' else None)
  proof.paste(img,(x,y))
 labs=['Main lockup · gold Persian lettering','Floral symbol · three independent woven pieces']
 for row,(orig,mark,origin,edge) in enumerate([
   (a.main_input,main_mark,(BASE[0]+main_box[0],BASE[1]+main_box[1]),(941,294,1081,434)),
   (a.symbol_input,symbol,(sym_box[0],sym_box[1]),(168,88,308,228))]):
  y=139+row*325
  d.text((26,y-31),labs[row],font=head,fill='#F4E9D8')
  with Image.open(orig) as pic: original=pic.convert('RGB')
  place((26,y,337,280),original,'#101014')
  surface=checker((290,280))
  place((391,y,290,280),mark,surface)
  delta=(edge[0]-origin[0],edge[1]-origin[1],edge[2]-origin[0],edge[3]-origin[1])
  orig_edge=original.crop(edge).resize((280,280),Image.Resampling.NEAREST)
  alpha_edge=mark.crop(delta).resize((280,280),Image.Resampling.NEAREST)
  place((708,y,302,280),orig_edge,'#101014')
  place((1039,y,303,280),alpha_edge,checker((303,280)))
  if row==0: d.line((26,y+302,1341,y+302),fill='#494047')
 proof.save(p/'proof'/'source-and-alpha-edges.png',compress_level=7)

def resized_icon(master,size):
 reduced=master.resize((size,size),Image.Resampling.LANCZOS)
 data=np.asarray(reduced).copy()
 # Lanczos can introduce sub-1% ringing far beyond a small icon's silhouette.
 # Remove the isolated almost-transparent samples at export sizes only.
 data[data[...,3]<=2]=0
 return Image.fromarray(data)


def validate_artifacts(p,a,main_mark,main_box,symbol,sym_box):
 rgba1=np.asarray(main_mark);rgba2=np.asarray(symbol)
 with Image.open(a.main_input) as source:
  src=np.array(source.crop(BASE).crop(main_box))
  intact1=np.array_equal(rgba1[...,:3][rgba1[...,3]==255],src[rgba1[...,3]==255])
 with Image.open(a.symbol_input) as source:
  src=np.array(source.crop(sym_box))
  intact2=np.array_equal(rgba2[...,:3][rgba2[...,3]==255],src[rgba2[...,3]==255])
 assert intact1 and intact2
 counts=[]
 for mark,want in [(rgba1,1),(rgba2,3)]:
  alpha=mark[...,3]
  labels,num=ndimage.label(alpha>127)
  sizes=np.bincount(labels.ravel())[1:]
  assert num==want and np.min(sizes)>5000
  assert np.all(mark[...,:3][alpha==0]==0)
  assert np.any((alpha>0)&(alpha<255))
  counts.append({'pieces':int(num),'exact_opaque_rgb':int((alpha==255).sum()),'transparent':int((alpha==0).sum()),'partial_alpha':int(((alpha>0)&(alpha<255)).sum())})
 with Image.open(p/'launcher'/'icon.ico') as ico:
  ico_sizes=sorted(ico.ico.sizes())
  assert ico_sizes==[(s,s) for s in (16,24,32,48,64,128,256)]
  for size in ico_sizes:
   alpha=ico.ico.getimage(size).convert('RGBA').getchannel('A')
   assert alpha.getpixel((0,0))==0 and alpha.getextrema()[1]==255
 for f in (p/'app').glob('*.webp'):
  with Image.open(f) as picture:
   assert picture.mode=='RGBA' and picture.getchannel('A').getextrema()==(0,255)
 def details(path):
  return {'path':str(path),'sha256':hashlib.sha256(path.read_bytes()).hexdigest()}
 trace={'source_main':details(a.main_input),'source_symbol':details(a.symbol_input),
  'main_source_box_xyxy':[BASE[0]+main_box[0],BASE[1]+main_box[1],BASE[0]+main_box[2],BASE[1]+main_box[3]],
  'symbol_source_box_xyxy':list(sym_box),
  'main':counts[0],'symbol':counts[1],'ico_sizes':[list(x) for x in ico_sizes],
  'outputs':{str(f.relative_to(p)):hashlib.sha256(f.read_bytes()).hexdigest() for dirn in ('master','app','launcher') for f in sorted((p/dirn).iterdir())}}
 (p/'proof'/'provenance.json').write_text(json.dumps(trace,indent=2),encoding='utf-8')


def main():
 parser=argparse.ArgumentParser(description=__doc__)
 parser.add_argument('--main-input',type=Path,required=True)
 parser.add_argument('--symbol-input',type=Path,required=True)
 parser.add_argument('--out',type=Path,required=True)
 a=parser.parse_args()
 p=a.out
 for sub in ['master','app','launcher','proof']:
  (p/sub).mkdir(parents=True,exist_ok=True)
 with Image.open(a.main_input) as im:
  assert im.size==(2752,1536)
  rgb=im.convert('RGB').crop(BASE)
  mask,points=main_alpha()
  main_mark,main_box=masked(rgb,mask)
  over=rgb.copy()
  ImageDraw.Draw(over).line([tuple(x) for x in points]+[tuple(points[0])],fill='#40FFB7',width=1)
  over.save(p/'proof'/'trace.png')
 with Image.open(a.symbol_input) as im:
  assert im.size==(1024,1024)
  rgb_sym=im.convert('RGB')
  mask2=symbol_alpha(rgb_sym)
  symbol,sym_box=masked(rgb_sym,mask2)
 main_mark.save(p/'master'/'main-lockup.png',compress_level=8)
 symbol.save(p/'master'/'floral-symbol.png',compress_level=8)
 for name,master in [('main',main_mark),('symbol',symbol)]:
  max_edge=400
  app=master.copy()
  app.thumbnail((max_edge,max_edge),Image.Resampling.LANCZOS)
  app.save(p/'app'/('fyby-'+name+'.webp'),lossless=True,method=6,exact=True)
 # Create small launcher sizes with a tight safe margin from the same photographic lockup.
 canvas=Image.new('RGBA',(1024,1024))
 brand=main_mark.copy()
 brand.thumbnail((972,972),Image.Resampling.LANCZOS)
 canvas.alpha_composite(brand,((canvas.width-brand.width)//2,(canvas.height-brand.height)//2))
 # Tauri's standalone PNGs preserve the complete Lanczos coverage, including
 # the first two alpha levels. The favicon and ICO frames trim those samples.
 sizes={'icon.png':512,'32x32.png':32,'128x128.png':128,'128x128@2x.png':256}
 for filename,sz in sizes.items():
  canvas.resize((sz,sz),Image.Resampling.LANCZOS).save(p/'launcher'/filename,compress_level=8)
 resized_icon(canvas,32).save(p/'launcher'/'favicon-32.png',compress_level=8)
 entries=[16,24,32,48,64,128,256]
 frame_images=[resized_icon(canvas,s) for s in entries]
 canvas.save(p/'launcher'/'icon.ico',sizes=[(s,s) for s in entries],append_images=frame_images)
 canvas.save(p/'launcher'/'favicon.ico',sizes=[(s,s) for s in (16,24,32,48)],append_images=frame_images)
 proof_backgrounds(p,[('main-lockup',main_mark),('floral-symbol',symbol)])
 cutout_proof(p,a,main_mark,main_box,symbol,sym_box)
 validate_artifacts(p,a,main_mark,main_box,symbol,sym_box)
 print(main_mark.size,main_box, symbol.size,sym_box, flush=True)
if __name__=='__main__': main()
