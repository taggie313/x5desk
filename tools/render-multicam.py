"""Render a saved multicam edit at review resolution with camera 1 audio."""
import argparse
from functools import lru_cache
import json
import math
from pathlib import Path
import subprocess

import cv2
import numpy as np


def pose(keys, t, pano):
    if not keys:
        return (0, 0, 0, 90 if pano else 70)
    a = next((k for k in reversed(keys) if k['t'] <= t), keys[0])
    b = next((k for k in keys if k['t'] >= t), keys[-1])
    if a is b:
        return tuple(a['pose'])
    u = (t-a['t']) / (b['t']-a['t'])
    delta = np.subtract(b['pose'], a['pose'], dtype=float)
    for i in ([0, 2] if pano else [2]):
        delta[i] = (delta[i]+180) % 360 - 180
    return tuple(a['pose'] + u*delta)


@lru_cache(maxsize=4)
def lookup(w, h, angles, pano):
    yaw, pitch, roll, fov = np.deg2rad(angles)
    y,x = np.mgrid[:540, :960].astype(np.float32)
    scale = np.float32(math.tan(fov/2) / 480)
    x,y = (x-479.5)*scale, (269.5-y)*scale
    c,s = math.cos(roll), math.sin(roll)
    x,y = x*c-y*s, x*s+y*c
    if pano:
        c,s = math.cos(pitch), math.sin(pitch)
        z,y = c-s*y, s+c*y
        u = (np.arctan2(x,z)+float(yaw))/(2*math.pi)+.5
        v = .5-np.arctan2(y,np.hypot(x,z))/math.pi
        v = np.clip(v,.5/h,1-.5/h)
    else:
        u = .5+.5*(x+float(yaw))
        v = .5-.5*(y+float(pitch))*w/h
    return cv2.convertMaps((u*w-.5).astype('f'), (v*h-.5).astype('f'), cv2.CV_16SC2)


def render(folder, edit, out):
    data = json.loads(edit.read_text())
    sources = json.loads((folder/'sources.json').read_text())
    n = len(sources)
    lags, keys, cuts = (data[k] for k in ['lags','keys','cuts'])
    if (data['version'] != 1 or len(lags) != n or len(keys) != n or
            not all(map(math.isfinite,lags)) or lags[0] != 0 or cuts[0]['t'] != 0 or
            any(type(c['i']) is not int or not 0 <= c['i'] < n for c in cuts)):
        raise ValueError('Invalid camera list or cuts')
    trims = [(v-min(lags))/1000 for v in lags]
    files = [folder/f'camera-{i+1}.mp4' for i in range(n)]
    readers = [cv2.VideoCapture(str(p)) for p in files]
    if not all(r.isOpened() and abs(r.get(cv2.CAP_PROP_FPS)-30)<.001 for r in readers):
        raise ValueError('Missing or invalid proxy')
    frames = min(int(r.get(cv2.CAP_PROP_FRAME_COUNT))-round(30*t) for r,t in zip(readers,trims))
    if frames <= 0:
        raise ValueError('Empty timeline')
    for track in [cuts,*keys]:
        if any(not 0 <= k['t'] < frames/30 or (i and track[i-1]['t']>=k['t']) for i,k in enumerate(track)):
            raise ValueError('Invalid timeline')
    for row in keys:
        for k in row:
            p = k['pose']
            if len(p)!=4 or not all(map(math.isfinite,p)) or not 20<=p[3]<=145:
                raise ValueError('Invalid angle')
    cmd = ['ffmpeg','-v','error','-nostdin','-n','-f','rawvideo','-s','960x540',
           '-pix_fmt','bgr24','-r','30','-i','-','-ss',str(trims[0]),'-i',files[0],
           '-map','0:v','-map','1:a:0?','-t',str(frames/30),'-c:v','libx264',
           '-preset','veryfast','-crf','18','-pix_fmt','yuv420p','-c:a','aac',out]
    with subprocess.Popen(cmd,stdin=subprocess.PIPE) as enc:
        for r,trim in zip(readers,trims):
            r.set(cv2.CAP_PROP_POS_FRAMES,round(30*trim))
        for j in range(frames):
            t = j/30
            i = next(c['i'] for c in reversed(cuts) if c['t']<=t)
            if not all(r.grab() for r in readers):
                raise RuntimeError('Early end of proxy')
            ok, frame = readers[i].retrieve()
            if not ok:
                raise RuntimeError('Frame unavailable')
            h,w = frame.shape[:2]
            pano = sources[i]['pano']
            xy = lookup(w,h,pose(keys[i],t,pano),pano)
            image = cv2.remap(frame,*xy,cv2.INTER_LINEAR,
                              borderMode=cv2.BORDER_WRAP if pano else cv2.BORDER_CONSTANT)
            enc.stdin.write(image.tobytes())
        enc.stdin.close()
        if enc.wait():
            raise RuntimeError('MP4 export failed')
    for r in readers:
        r.release()


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('folder','edit','output'):
        parser.add_argument(name,type=Path)
    args = parser.parse_args()
    cv2.setNumThreads(3)
    render(args.folder,args.edit,args.output)
