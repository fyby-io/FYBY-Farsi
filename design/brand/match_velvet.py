"""Rebuild sampled icon textiles and gold heading tile from the original photograph.
Usage: python match_velvet.py --photo ORIGINAL.jpg --pack ORIGINAL_PLUSH_KASHAN --out OUTPUT
Dependencies: numpy, pillow, scipy. No downloaded model, generated texture or random state.
"""
import argparse, hashlib, json
from pathlib import Path
import numpy as np
from PIL import Image
from scipy import ndimage
M1=np.array([[.4122214708,.2119034982,.0883024619],[.5363325363,.6806995451,.2817188376],[.0514459929,.1073969566,.6299787005]],dtype='f')
M2=np.array([[.2104542553,1.9779984951,.0259040371],[.793617785,-2.428592205,.7827717662],[-.0040720468,.4505937099,-.808675766]],dtype='f')
I1=np.linalg.inv(M1);I2=np.linalg.inv(M2)
PANEL=[(1031,651,1101,727),(1036,746,1098,825),(1326,614,1474,641),(1389,668,1462,729),(1164,899,1246,949),(1252,921,1303,968),(1406,946,1500,974),(1669,721,1737,797),(1533,879,1597,921),(1520,622,1619,656),(1072,833,1108,861)]
GOLD_INTERIOR=[(1185,857),(1229,751),(1330,824),(1428,905),(1637,764),(1508,798),(1595,826)]
Q=np.array([0,.003,.015,.04,.08,.15,.25,.40,.5,.6,.75,.85,.92,.96,.985,.997,1])
def lab(x):
    s=x.astype(np.float32)/255
    linear=np.where(s<=.04045,s/12.92,((s+.055)/1.055)**2.4)
    return np.cbrt(linear@M1)@M2
def srgb(x):
    linear=np.clip((x@I2)**3@I1,0,1)
    return np.rint(np.clip(np.where(linear<=.0031308,12.92*linear,1.055*linear**(1/2.4)-.055),0,1)*255).astype(np.uint8)
def smooth(a,b,x):
    x=np.clip((x-a)/(b-a),0,1);return x*x*(3-2*x)
def hexrgb(x): return '#'+''.join('%02X'%int(round(float(v))) for v in x)
def light(rgb):
    s=rgb.astype('f')/255
    l=np.where(s<=.04045,s/12.92,((s+.055)/1.055)**2.4)
    return l@np.array([.2126,.7152,.0722])
def swatches(rgb):
    l=lab(rgb)[:,0];o=np.argsort(l);n=len(o)
    return {str(p): {'hex':hexrgb(np.median(rgb[o[max(0,int((p-.5)*n/100)):max(1,int((p+.5)*n/100))]],axis=0)), 'relative_Y':round(float(np.percentile(light(rgb),p)),6)} for p in [5,25,50,75,95]}
def weight(x):
    l,a,b=np.moveaxis(x,-1,0);h=(np.degrees(np.arctan2(b,a))+180)%360-180;c=np.hypot(a,b)
    # The deep-rosewood source used in this project has brown/red pile at h~25 degrees, and copper at h~60.
    # Taper smoothly in both luminance and hue so copper thread, gold trim and the ivory plane keep their old color.
    return smooth(-9,10,h)*(1-smooth(35,52,h))*smooth(.003,.022,c)*smooth(.055,.13,l)*(1-smooth(.47,.62,l))*(1-smooth(.085,.118,c)*smooth(.34,.47,l))
def arrays(path):return np.array(Image.open(path).convert('RGBA'))
def run(args):
    photo=Image.open(args.photo).convert('RGB');im=np.asarray(photo);assert photo.size==(2752,1536)
    pack=Path(args.pack);out=Path(args.out)
    for group in ('ui','artwork','masters','launcher','proof','heading','recipe'):(out/group).mkdir(parents=True,exist_ok=True)
    # Sample real velvet in eleven clear interior patches. None intersect piping, lettering, or its cast shadow.
    target_rgb=np.concatenate([im[y:y2,x:x2].reshape(-1,3) for x,y,x2,y2 in PANEL])
    assert np.percentile(target_rgb[:,1],99.9)<18
    target=lab(target_rgb);order=np.argsort(target[:,0]);n=len(target)
    # Robust artist-independent color curve across lightness percentiles, in a perceptual color space.
    t=np.stack([np.median(target[order[max(0,int((q-.008)*n)):min(n,max(1,int((q+.008)*n))) ]],0) for q in Q])
    allm=[]
    for path in sorted((pack/'masters').glob('*.png')):
        rgba=arrays(path);l=lab(rgba[...,:3]);m=(weight(l)>.91)&(rgba[...,3]>=240)
        allm.append(l[m,0])
    s=np.quantile(np.concatenate(allm),Q)
    def transfer(rgba):
        l=lab(rgba[...,:3]);w=weight(l)
        mapped=np.stack([np.interp(l[...,0],s,t[:,j]) for j in range(3)],-1)
        # Keep fiber relief in tightly woven regions and original contact-shadows at the contour.
        mapped[...,0]+=.17*(l[...,0]-ndimage.gaussian_filter(l[...,0],1.10))
        mapped[...,0]+=.48*np.minimum(0,l[...,0]-s[1])+.23*np.maximum(0,l[...,0]-s[-2])
        mixed=l+(mapped-l)*w[...,None]
        outimg=rgba.copy();change=(w>.0001)&(rgba[...,3]>0);outimg[change,:3]=srgb(mixed[change])
        return outimg,w
    report={'photo_sha256':hashlib.sha256(Path(args.photo).read_bytes()).hexdigest(),'image_size':[2752,1536],'source_rectangles_xyxy':PANEL,'source_velvet_pixels':len(target),'source_velvet':swatches(target_rgb),'assets':{},'calibration_input_pack':'Deep rosewood v2, 28 transparent plush icons','mapping':'Photographic 17-knot OKLab rank transfer, hue/chroma/highlight protection, local fiber detail. WebP encoding is lossless.'}
    for group,extension in [('masters','png'),('ui','webp'),('artwork','webp')]:
        outputs=[]
        for path in sorted((pack/group).glob('*.'+extension)):
            pixels=arrays(path);after,w=transfer(pixels)
            image=Image.fromarray(after)
            placement=out/group/path.name
            if extension=='webp':image.save(placement,lossless=True,method=6,exact=True)
            else:image.save(placement,optimize=True)
            decoded=arrays(placement);assert np.array_equal(pixels[...,3],decoded[...,3])
            solid=(pixels[...,3]>240)
            protected=solid&(w<.0001)
            assert np.array_equal(pixels[protected,:3],decoded[protected,:3])
            core=solid&(w>.91)
            if core.any():outputs.append(decoded[core,:3])
            report['assets'][str(Path(group)/path.name)]={'alpha_identical':True,'protected_rgb_identical':True,'core_pixels':int(core.sum()),'selected_pct_of_visible_pixels':round(float((w[solid]>.5).mean()*100),2)}
        report[group+'_velvet']=swatches(np.concatenate(outputs))
    for path in sorted((pack/'launcher').glob('*.png')):
        a,_=transfer(arrays(path));Image.fromarray(a).save(out/'launcher'/path.name,optimize=True)
    ico=Image.open(pack/'launcher/icon.ico')
    frames=[Image.fromarray(transfer(np.array(ico.ico.getimage(size).convert('RGBA')))[0]) for size in sorted(ico.ico.sizes())]
    frames[-1].save(out/'launcher/icon.ico',sizes=sorted(ico.ico.sizes()),append_images=frames[:-1])
    before=arrays(pack/'send-key-rtl.webp');after,w=transfer(before)
    Image.fromarray(after).save(out/'send-key-rtl.webp',lossless=True,exact=True,method=6)
    plane=(before[...,3]>240)&(lab(before[...,:3])[...,0]>.70)
    assert np.array_equal(before[plane,:3],after[plane,:3])
    report['send_key']={'width':before.shape[1],'height':before.shape[0],'plane_protected_pixels':int(plane.sum()),'pale_plane_median':hexrgb(np.median(after[plane,:3],0)),'plane_rgb_identical':True}
    # Find an interior patch with naturally matching seams and a brightness close to the captured thread overall.
    x0,y0,x1,y1=960,590,1770,985;letters=im[y0:y1,x0:x1];r,g,b=letters.astype('f').transpose(2,0,1)
    gold=(r>60)&(g>35)&(g>.41*r)&(b>.05*r)&(b<.84*r)
    gold=ndimage.binary_closing(gold,iterations=1);depth=ndimage.distance_transform_edt(gold)
    inner=np.zeros(gold.shape,dtype=bool)
    for x,y in GOLD_INTERIOR:
        gy,gx=np.ogrid[:gold.shape[0],:gold.shape[1]]
        inner|=((gx-(x-x0))**2+(gy-(y-y0))**2<28**2)
    gold_core=letters[(depth>7)&inner];gold_median=np.median(gold_core,axis=0)
    best=None
    for cx,cy in GOLD_INTERIOR:
        for side in [18,20,22,24,26]:
            for oy in range(-6,7,2):
                for ox in range(-6,7,2):
                    x=cx-side//2+ox;y=cy-side//2+oy
                    if depth[y-y0:y-y0+side,x-x0:x-x0+side].min()<3:continue
                    arr=im[y:y+side,x:x+side].astype('f');lum=np.mean(arr,axis=2)
                    edge=(np.abs(lum[:,-1]-lum[:,0]).mean()+np.abs(lum[-1]-lum[0]).mean())/2
                    grad=(np.abs(np.diff(lum,axis=1)).mean()+np.abs(np.diff(lum,axis=0)).mean())/2
                    m=np.median(arr.reshape(-1,3),axis=0)
                    score=edge/(grad+.1)+.038*np.mean(np.abs(m-gold_median))-.005*side
                    if best is None or score<best[0]:best=(score,x,y,side)
    _,x,y,side=best
    patch=im[y:y+side,x:x+side].copy()
    # Make the boundary periodic via the optimal periodic-plus-smooth decomposition (Moisan).
    # This subtracts only a slowly varying edge correction; internal photographed stitch phase/orientation is retained.
    a=patch.astype('f')
    v=np.zeros_like(a);v[0]+=a[-1]-a[0];v[-1]+=a[0]-a[-1];v[:,0]+=a[:,-1]-a[:,0];v[:,-1]+=a[:,0]-a[:,-1]
    i,j=np.ogrid[:side,:side]
    den=2*np.cos(2*np.pi*i/side)+2*np.cos(2*np.pi*j/side)-4;den[0,0]=1
    sh=np.fft.fft2(v,axes=(0,1))/den[...,None];sh[0,0]=0
    periodic=np.clip(np.rint(a-np.fft.ifft2(sh,axes=(0,1)).real),0,255).astype('uint8')
    tile=Image.fromarray(periodic)
    tile.save(out/'heading/fyby-gold-thread.png',optimize=True)
    tile.save(out/'heading/fyby-gold-thread.webp',lossless=True,exact=True,method=6)
    Image.fromarray(patch).save(out/'proof/gold-stroke-original-patch.png')
    def seam(p):
        f=p.astype(float);v=np.abs(f[-1]-f[0]).mean();h=np.abs(f[:,-1]-f[:,0]).mean()
        a=np.abs(np.diff(f,axis=0)).mean();b=np.abs(np.diff(f,axis=1)).mean()
        return {'wrap_vertical_to_interior':round(float(v/a),3),'wrap_horizontal_to_interior':round(float(h/b),3)}
    report['heading']={'source_box_xyxy':[x,y,x+side,y+side],'source_gold_core_pixels':len(gold_core),'gold_core_median':hexrgb(gold_median),'source_gold':swatches(gold_core),'untouched_crop_median':hexrgb(np.median(patch.reshape(-1,3),axis=0)),'tile_median':hexrgb(np.median(periodic.reshape(-1,3),axis=0)),'tile':swatches(periodic.reshape(-1,3)),'tile_px':side,'recommended_css_repeat_px':14,'relative_Y_source_median':round(float(np.median(light(patch.reshape(-1,3)))),6),'relative_Y_tile_median':round(float(np.median(light(periodic.reshape(-1,3)))),6),'seam_source':seam(patch),'seam_tile':seam(periodic),'periodic_correction_mean_absolute_rgb':round(float(abs(periodic.astype(float)-patch).mean()),2)}
    (out/'proof/measurements.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
    print('SOURCE',report['source_velvet'],'MASTER',report['masters_velvet'],'UI',report['ui_velvet'],'SEND',report['send_key'],'HEADING',report['heading'])
if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--photo',required=True);p.add_argument('--pack',required=True);p.add_argument('--out',required=True)
    run(p.parse_args())
