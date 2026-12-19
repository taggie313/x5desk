"""Local camera-space stitching experiment. Output silent SDR comparisons only."""
import argparse
import csv
from fractions import Fraction
import json
from pathlib import Path
import subprocess as sp

import cv2
import numpy as np
from seam_residual import displacement
from seam_temporal import BENCH

# The long axis follows the seam great circle. Column 450 is the overlap centre.
def geometry(grid):
    angle = np.arange(1800,dtype='f')[:,None]*np.pi/900
    cross = np.arange(-450,451,dtype='f')[None,:]/5
    z = np.cos(angle)*np.cos(np.deg2rad(cross))
    bottom = np.clip((-z-.9063)/(.9848-.9063),0,1)
    def weight(half):
        ramp = np.clip(.5-cross/(2*half),0,1)
        a,b = grid[...,2]
        total = a*ramp+b*(1-ramp)
        if np.any(total<1e-6):
            raise ValueError('Uncovered projection')
        return (ramp*a/total).astype('f')
    return weight(3+4.5*bottom),weight(3-1.5*bottom),bottom


def field_tenths(left,right,valid):
    degrees,accepted = displacement(left,right,valid)
    return degrees*10,accepted


def smooth(old,target,fps):
    """Input and output fields are in tenths of a degree."""
    # Bound both time response and spatial slope, in angular units.
    target = np.convolve(np.pad(target,30,mode='wrap'),np.hanning(61)/30,'valid')
    target = np.clip(target,-6,6)
    if old is None:
        return target
    step = (target-old)*(1-np.exp(-1/(fps*.16)))
    return old+np.clip(step,-20/fps,20/fps)


def views():
    x,y = np.meshgrid((np.arange(480,dtype='f')-239.5)/480,
                      (np.arange(480,dtype='f')-239.5)/480)
    row = 900/np.pi*np.arctan(y)
    col = 450+900/np.pi*np.arctan2(x,np.hypot(y,1))
    return [(col,(row+i).astype('f')) for i in (450,900,1350)]


def metrics(image,left,right,weight,prev,region):
    # Residual from the locally dominant eye is a proxy for double edges.
    def high(x):
        return x-cv2.GaussianBlur(x,(0,0),1.4)
    detail = high(image)
    ref = np.where(weight>=.5,high(left),high(right))
    out = [float(abs(detail-ref)[region].mean())]
    if prev is not None:
        out.append(float(abs(detail-prev)[region].mean()))
    else:
        out.append(None)
    return out,detail


def detail_gain(luma,prior,gain,fps):
    # Comparing the same lens across frames avoids treating parallax as motion.
    if prior is None:
        return np.zeros_like(luma)
    motion = cv2.GaussianBlur(abs(luma-prior),(0,0),4)*fps/30
    target = .45*np.clip(1-motion/12,0,1)
    # Fast release for moving objects and slow recovery to avoid pumping.
    return np.minimum(target,gain+(target-gain)*(1-np.exp(-1/(fps*.15))))


def center_guard(width):
    """Relax the centre gradient. Ease in detail away from the join."""
    distance = abs(np.arange(width, dtype='f') - (width-1)/2)
    x = np.clip((distance-1)/6,0,1)
    return x*x*(3-2*x)


def run(path,out,control,starts,seconds,motion_gate=False,protect_center=False,protect_sides=False):
    out.mkdir(mode=0o700)
    binary = Path(__file__).resolve().parents[1]/'target/debug/examples/seam_maps'
    (_,guard,w,_,_),maps = BENCH['maps'](binary,path,control)
    if guard!=(0 if control else 5):
        raise ValueError('Expected premium X6 or bare X5')
    tracks = json.loads(sp.check_output(['ffprobe','-v','error','-select_streams','v',
        '-show_entries','stream=width,height,avg_frame_rate,nb_frames,duration,start_time',
        '-of','json',path]))['streams']
    a,b = tracks
    if a!=b or a['width']!=w or a['height']!=w or float(a['start_time'])!=0:
        raise ValueError('Expected synchronized square lenses')
    fps = float(Fraction(a['avg_frame_rate']))
    n = round(seconds*fps)
    if n<2 or any(t<0 or t+seconds>float(a['duration']) for t in starts):
        raise ValueError('Invalid window')
    raw = sp.check_output([binary,path,'--x5-control' if control else '--x6','--globe'])
    grid = np.frombuffer(raw.split(b'\n',1)[1],'<f4').reshape(2,1800,901,3)
    base,narrow,bottom = geometry(grid)
    valid = (maps[int(not control),...,2]>=.999).all(axis=0)
    # Decode both variants from identical 1920-square lens images.
    pair = np.ascontiguousarray((maps[int(not control),...,:2]+.5)*1920/w-.5)
    coords = np.ascontiguousarray((grid[...,:2]+.5)*1920/w-.5)
    crops = views()
    band = slice(410,491)
    base = base[:,band]
    change = (narrow[:,band]-base)[:,:,None]
    strip = np.arange(-40,41,dtype='f')[None,:]
    taper = np.clip((40-abs(strip))/25,0,1)
    candidate = base
    if protect_center or protect_sides:
        guard = center_guard(change.shape[1])[None,:]
        change *= guard[:,:,None]
        both = (grid[:, :, band, 2]>.999).all(axis=0)
        candidate = base + (.5-base)*(1-guard)*(1 if protect_sides else bottom[:,band])*both
        taper = taper*(1-bottom[:,band])
    zones = {'side':(bottom[:,band]==0)&(abs(strip)<=15),
             'bottom':(bottom[:,band]==1)&(abs(strip)<=30)}
    commands = ['ffmpeg','-nostdin','-v','error','-xerror','-n']
    enc = commands+['-f','rawvideo','-pix_fmt','bgr24','-s','1440x960','-r',a['avg_frame_rate'],
                    '-i','-','-c:v','libx264','-crf','15','-preset','veryfast','-pix_fmt','yuv420p',
                    '-movflags','+faststart',out/'comparison.mp4']
    with sp.Popen(enc,stdin=sp.PIPE) as writer,(out/'metrics.csv').open('w') as log:
        csvout = None
        for start in starts:
            old = None
            previous = {}
            last_field = {}
            prior_luma = gain = None
            graph = '[0:v:1][0:v:0]hstack=shortest=1,scale=3840:1920,format=bgr24[v]'
            dec = commands+['-ss',str(start),'-i',path,'-filter_complex',graph,'-map','[v]',
                            '-frames:v',str(n),'-fps_mode','passthrough','-f','rawvideo','-']
            with sp.Popen(dec,stdout=sp.PIPE) as reader:
                try:
                    for k in range(n):
                        data = reader.stdout.read(3840*1920*3)
                        eyes = np.hsplit(np.frombuffer(data,np.uint8).reshape(1920,3840,3),2)
                        def gray(img):
                            return cv2.cvtColor(img,cv2.COLOR_BGR2GRAY).astype('f')
                        eyes = [np.ascontiguousarray(e) for e in eyes]
                        samples = [gray(cv2.remap(e,m,None,cv2.INTER_LINEAR)) for e,m in zip(eyes,pair)]
                        shift,accepted = field_tenths(*samples,valid)
                        field = smooth(old,shift,fps)
                        step = 0 if old is None else abs(field-old).max()/10
                        old = field
                        # Stitch full colour views. Only the overlap needs both eyes.
                        image = np.empty((1800,901,3),np.uint8)
                        image[:,:491] = cv2.remap(eyes[0],coords[0,:,:491],None,cv2.INTER_LINEAR)
                        image[:,491:] = cv2.remap(eyes[1],coords[1,:,491:],None,cv2.INTER_LINEAR)
                        left = image[:,band].astype('f')
                        right = cv2.remap(eyes[1],coords[1,:,band],None,cv2.INTER_LINEAR).astype('f')
                        def moved(values):
                            delta = values[::2,None].astype('f')*.5*taper
                            # Do not move a pixel into an invalid part of the lens.
                            dx = (450+strip+delta).astype('f')
                            dy = np.broadcast_to(np.arange(1800,dtype='f')[:,None],dx.shape).copy()
                            ok = cv2.remap(grid[1,:,:,2],dx,dy,cv2.INTER_LINEAR)>.999
                            dx = np.where(ok,dx,450+strip)
                            uv = cv2.remap(coords[1],dx,dy,cv2.INTER_LINEAR)
                            return cv2.remap(eyes[1],uv,None,cv2.INTER_LINEAR).astype('f')
                        luma = gray(left)
                        gain = detail_gain(luma,prior_luma,gain,fps) if motion_gate else np.ones_like(luma)
                        prior_luma = luma
                        def blend(r,detail):
                            result = r+(left-r)*(candidate if detail else base)[:,:,None]
                            if detail:
                                diff = left-r
                                result += gain[:,:,None]*change*(diff-cv2.GaussianBlur(diff,(0,0),2))
                            return np.clip(result,0,255).astype('uint8')
                        row = dict(start=start,frame=k,accepted=accepted,step=step,
                                   max_shift=abs(field).max()/10,
                                   slope=abs(field-np.roll(field,1)).max())
                        outputs = []
                        adaptive = moved(field)
                        for name,r,detail in [('base',right,False),('nadir',right,True),
                                ('instant',moved(np.clip(shift,-6,6)),True),('smooth',adaptive,True)]:
                            result = blend(r,detail)
                            if name in ('instant','smooth'):
                                current = field if name=='smooth' else np.clip(shift,-6,6)
                                prior = last_field.get(name,current)
                                # Hold the decoded scene fixed and change only the displacement.
                                drift = cv2.absdiff(result,blend(moved(prior),detail))
                                row[name+'_warp_change'] = float(drift[zones['side']].mean()) if k else None
                                row[name+'_slope'] = abs(current-np.roll(current,1)).max()
                                last_field[name] = current
                            residual = gray(left)-gray(r)
                            residual = abs(residual-cv2.GaussianBlur(residual,(0,0),1.4))
                            for zone,mask in zones.items():
                                key = name+'_'+zone
                                (edge,temporal),hp = metrics(gray(result),gray(left),gray(r),base,
                                                             previous.get(key),mask)
                                previous[key] = hp
                                row[key+'_mismatch'] = float(residual[mask].mean())
                                row[key+'_edge'] = edge
                                row[key+'_temporal'] = temporal
                            if name in ('base','smooth'):
                                image[:,band] = result
                                outputs.append(np.hstack([cv2.remap(image,x,y,cv2.INTER_LINEAR)
                                                          for x,y in crops]))
                        frame = np.vstack(outputs)
                        for y,label in [(30,'Recorded calibration'),(510,'Adaptive + nadir')]:
                            cv2.putText(frame,label,(14,y),cv2.FONT_HERSHEY_SIMPLEX,.65,(0,0,0),4)
                            cv2.putText(frame,label,(14,y),cv2.FONT_HERSHEY_SIMPLEX,.65,(255,255,255),1)
                        writer.stdin.write(frame.tobytes())
                        if csvout is None:
                            csvout = csv.DictWriter(log,fieldnames=row)
                            csvout.writeheader()
                        csvout.writerow(row)
                    log.flush()
                finally:
                    reader.stdout.close()
                if reader.wait():
                    raise RuntimeError('Decode failed')
        writer.stdin.close()
        if writer.wait():
            raise RuntimeError('Encode failed')


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path',type=Path)
    parser.add_argument('out',type=Path)
    parser.add_argument('--start',type=float,nargs='+',required=True)
    parser.add_argument('--seconds',type=float,default=1)
    parser.add_argument('--x5-control',action='store_true')
    parser.add_argument('--motion-gate',action='store_true')
    parser.add_argument('--protect-center',action='store_true')
    parser.add_argument('--protect-sides',action='store_true')
    args = parser.parse_args()
    cv2.setNumThreads(2)
    run(args.path,args.out,args.x5_control,args.start,args.seconds,args.motion_gate,args.protect_center,args.protect_sides)
