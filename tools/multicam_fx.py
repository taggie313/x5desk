"""Local lens projection, audio clock fitting and restrained RGB balancing."""
import json
import math
import os
import subprocess as sp

import cv2
import numpy as np


def geometry(binary, src):
    raw = sp.check_output([binary, src], env=dict(os.environ, X5_FREEFRAME_GEOMETRY='1'),
                          text=True)
    crop, dx, dy, calib = raw.split()
    p = list(map(float, calib.split('_')))
    if (len(p) != 29 or p[0] != 1 or p[-4:] != [7744,7744,193,393216]
            or not 0 < float(crop) <= 7744 or not np.isfinite(p).all()):
        raise ValueError('Unsupported FreeFrame optics')
    return (float(crop),float(dx),float(dy),*p[1:6],*p[12:25])


def project(x, y, lens):
    """Map a perspective image plane (+y down) to normalized square texture coordinates."""
    crop, sx, sy, xi, fx, fy, cx, cy, *d = lens
    den = 1+xi*np.sqrt(1+x*x+y*y)
    x, y = x/den, y/den
    r = x*x+y*y
    radial = 1+r*(d[0]+r*(d[1]+r*(d[2]+r*(d[3]+r*d[4]))))
    a, b = d[5]+d[7]*r, d[6]+d[8]*r
    u = x*radial+(2*x*x+r)*a+2*x*y*b+r*(d[9]+r*d[11])
    v = y*radial+(2*y*y+r)*b+2*x*y*a+r*(d[10]+r*d[12])
    return .5+(cx-3872-sx+fx*u)/crop, .5+(cy-3872-sy+fy*v)/crop


def rectify(src, dst, lens):
    # A 90 degree square intermediate, matching the editor's normalized flat plane.
    n = 960
    axis = (np.arange(n,dtype='f')+.5)*2/n-1
    u,v = project(axis[None,:],axis[:,None],lens)
    cap = cv2.VideoCapture(str(src))
    fps = cap.get(cv2.CAP_PROP_FPS)
    w = int(cap.get(cv2.CAP_PROP_FRAME_WIDTH))
    maps = cv2.convertMaps(u*w-.5,v*w-.5,cv2.CV_16SC2)
    cmd = ['ffmpeg','-v','error','-n','-f','rawvideo','-s',f'{n}x{n}','-pix_fmt','bgr24',
           '-r',str(fps),'-i','-','-i',src,'-map','0:v','-map','1:a:0?','-vf','fps=30',
           '-c:v','libx264','-pix_fmt','yuv420p','-g','15','-crf','18','-c:a','aac',dst]
    count = 0
    with sp.Popen(cmd,stdin=sp.PIPE) as enc:
        while True:
            ok, frame = cap.read()
            if not ok:
                break
            enc.stdin.write(cv2.remap(frame,*maps,cv2.INTER_LINEAR).tobytes())
            count += 1
        enc.stdin.close()
        if enc.wait() or not count or count != int(cap.get(cv2.CAP_PROP_FRAME_COUNT)):
            raise ValueError('Incomplete FreeFrame proxy')
    cap.release()


def audio(path, start, length, hz=8000):
    return np.frombuffer(sp.check_output(['ffmpeg','-nostdin','-v','error','-ss',str(start),
        '-i',path,'-t',str(length),'-vn','-ac','1','-ar',str(hz),'-f','f32le','-']),'<f4')


def locate(a,b,hz=8000):
    """Return the unique offset of a inside b, ignoring weak or repetitive windows."""
    if len(a)<hz or len(b)<len(a) or a.std()<1e-5:
        return None
    corr = cv2.matchTemplate(b[None,:],a[None,:],cv2.TM_CCOEFF_NORMED)[0]
    peak = int(corr.argmax())
    score = float(corr[peak])
    corr[max(0,peak-hz//30):peak+hz//30+1] = -1
    if score<.32 or score-corr.max()<.08:
        return None
    return peak/hz,score


def duration(path):
    return float(sp.check_output(['ffprobe','-v','error','-show_entries','format=duration',
                                  '-of','csv=p=0',path]))


def clock(ref, other, lag=0., radius=2.):
    """Estimate other_time = offset + rate * reference_time in seconds."""
    stop = min(duration(ref),duration(other)-lag)
    start = max(0,-lag)
    if stop-start<6:
        raise ValueError('Need at least six shared seconds')
    points = []
    for t in np.linspace(start,stop-2,9):
        lo = max(0,t+lag-radius)
        hit = locate(audio(ref,t,2),audio(other,lo,2+2*radius))
        if hit:
            points.append((t+1,lo+hit[0]-t))
    if len(points)<5:
        raise ValueError('Insufficient unique shared audio')
    x,y = np.array(points).T
    drift = np.median([(y[j]-y[i])/(x[j]-x[i]) for j in range(len(x)) for i in range(j)])
    good = abs(y-drift*x-np.median(y-drift*x))<.002
    if good.sum()<max(5,len(x)*.7) or np.ptp(x[good])<.6*(stop-start):
        raise ValueError('Inconsistent audio offsets')
    drift,lag = np.polyfit(x[good],y[good],1)
    if abs(drift)>.002:
        raise ValueError('Clock change exceeds 2000 ppm')
    if np.ptp(x[good])<30 or abs(drift)*np.ptp(x[good])<.001:
        lag,drift = np.median(y[good]),0.
    return float(lag),float(1+drift),int(good.sum())


def levels(path,trim,rate,seconds):
    cap = cv2.VideoCapture(str(path))
    values = []
    for t in np.linspace(.1,.9,7)*seconds:
        cap.set(cv2.CAP_PROP_POS_MSEC,1000*(trim+t*rate))
        ok,frame = cap.read()
        if not ok:
            continue
        rgb = cv2.resize(frame,(160,90),interpolation=cv2.INTER_AREA)[:,:,::-1]
        valid = rgb[(rgb.min(2)>12)&(rgb.max(2)<243)]
        if len(valid)>500:
            values.append(valid.mean(0))
    cap.release()
    if not values:
        raise ValueError('No usable midtones')
    return np.median(values,axis=0)


def timing(lags,rates):
    if (len(lags)!=len(rates) or rates[0]!=1 or
            not all(math.isfinite(v) and .998<=v<=1.002 for v in rates)):
        raise ValueError('Invalid camera rates')
    start = max(-lag/1000/rate for lag,rate in zip(lags,rates))
    return [max(0,lag/1000+start*rate) for lag,rate in zip(lags,rates)]


def analyze(folder, drift=False, color=False):
    path = folder/'sources.json'
    items = json.loads(path.read_text())
    files = [folder/i['file'] for i in items]
    if drift:
        for i,p in enumerate(files[1:],1):
            offset,rate,n = clock(files[0],p,items[i]['lag']/1000)
            items[i].update(lag=offset*1000,rate=rate,method=f'Audio {n}/9 · {(rate-1)*1e6:.1f} ppm')
    if color:
        rates = [i.get('rate',1) for i in items]
        trims = timing([i['lag'] for i in items],rates)
        seconds = min((duration(p)-t)/r for p,t,r in zip(files,trims,rates))
        means = [levels(p,t,r,seconds) for p,t,r in zip(files,trims,rates)]
        for item,m in zip(items,means):
            item['rgb'] = np.clip(means[0]/m,.8,1.25).tolist()
    path.write_text(json.dumps(items,indent=2))
