"""Trial a confidence-gated horizontal correction on the X6 seam grid only."""
import argparse
import json
from pathlib import Path
import runpy

import cv2
import numpy as np
from seam_diagnostics import offsets


def displacement(left,right,valid):
    estimates = offsets(left,right,valid)
    # Require agreement over neighboring degrees. Leave weak regions unchanged.
    neighbors = np.stack([np.roll(estimates,k) for k in range(-2,3)])
    center = np.ma.median(np.ma.masked_invalid(neighbors),axis=0).filled(0)
    accept = (abs(neighbors-center)<.25).sum(axis=0)>=3
    delta = np.where(accept,np.clip(center,-1.2,1.2),0)
    smooth = np.convolve(np.pad(np.repeat(delta,10),10,mode='wrap'),np.hanning(21)/10,'valid')
    return smooth,int(accept.sum())


def warp(right,valid,smooth):
    y,x = np.indices(right.shape,dtype='f')
    # Taper to zero before reaching the edge of the common test belt.
    shift = smooth[:,None]*10*np.clip((45-abs(x-75))/15,0,1)
    uv = (x+shift).astype('f')
    ok = cv2.remap(valid.astype('f'),uv,y,cv2.INTER_LINEAR)>.999
    return np.where(ok,cv2.remap(right,uv,y,cv2.INTER_LINEAR),right)


def correct(left,right,valid):
    smooth,n = displacement(left,right,valid)
    return warp(right,valid,smooth),n


def run(path,count):
    bench = runpy.run_path(str(Path(__file__).with_name('benchmark-seam.py')))
    binary = Path(__file__).resolve().parents[1]/'target/debug/examples/seam_maps'
    (_,guard,w,_,_),grid = bench['maps'](binary,path)
    if guard!=5:
        raise ValueError('Expected premium X6 clip')
    masks,_ = bench['masks'](grid)
    valid = (grid[1,...,2]>=.999).all(axis=0)
    from multicam_fx import duration
    rows = []
    for t in np.linspace(.05,.95,count)*duration(path):
        frame = bench['decode'](path,t,w)
        a,b = [cv2.remap(img,np.ascontiguousarray(g[...,:2]),None,cv2.INTER_LINEAR).astype('f')
               for img,g in zip(np.hsplit(frame,2),grid[1])]
        trial,n = correct(a,b,valid)
        row = dict(seconds=t,accepted_degrees=n)
        for label,eye in [('baseline',b),('trial',trial)]:
            diff = a-eye
            detail = abs(diff-cv2.GaussianBlur(diff,(0,0),3))
            for name,mask in masks.items():
                row[label+'_'+name] = float(detail[mask].mean())
        rows.append(row)
    print(json.dumps(rows,indent=2))


if __name__=='__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('path',type=Path)
    p.add_argument('--count',type=int,default=16)
    args = p.parse_args()
    run(args.path,args.count)
