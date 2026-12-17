"""Evaluate seam displacement on later frames that did not determine it."""
import argparse
import csv
from fractions import Fraction
import json
from pathlib import Path
import runpy
import subprocess
import sys

import cv2
import numpy as np
from seam_residual import displacement, warp

BENCH = runpy.run_path(str(Path(__file__).with_name('benchmark-seam.py')))


def burst(path, start, steps, width):
    select = '+'.join(f'eq(n,{k})' for k in steps)
    graph = f"[0:v:1][0:v:0]hstack=shortest=1,select='{select}',format=gray[p]"
    cmd = ['ffmpeg','-nostdin','-v','error','-xerror','-ss',str(start),'-i',path,
           '-filter_complex',graph,'-map','[p]','-frames:v',str(len(steps)),
           '-fps_mode','passthrough','-f','rawvideo','-']
    with subprocess.Popen(cmd,stdout=subprocess.PIPE) as proc:
        try:
            for k in steps:
                raw = proc.stdout.read(width*width*2)
                if len(raw)!=width*width*2:
                    raise ValueError('Incomplete burst')
                yield k,np.hsplit(np.frombuffer(raw,np.uint8).reshape(width,2*width),2)
        finally:
            proc.stdout.close()
        if proc.wait():
            raise RuntimeError('Decoder failed')


def measure(left,right,regions):
    diff = left-right
    hp = abs(diff-cv2.GaussianBlur(diff,(0,0),3))
    return {name:float(hp[mask].mean()) for name,mask in regions.items()}


def evaluate(path,control,count):
    binary = Path(__file__).resolve().parents[1]/'target/debug/examples/seam_maps'
    (_,guard,w,_,_),grid = BENCH['maps'](binary,path,control)
    if guard != (0 if control else 5):
        raise ValueError('Expected bare X5 or premium X6')
    streams = json.loads(subprocess.check_output(['ffprobe','-v','error','-select_streams','v',
        '-show_entries','stream=width,height,avg_frame_rate,nb_frames,duration,start_time',
        '-of','json',path]))['streams']
    a,b = streams
    if a!=b or a['width']!=w or a['height']!=w or float(a['start_time'])!=0:
        raise ValueError('Expected synchronized square lenses')
    fps = float(Fraction(a['avg_frame_rate']))
    length = float(a['duration'])
    steps = [0,1,round(.2*fps),round(.5*fps),round(fps)]
    if length<count*1.05 or count<1:
        raise ValueError('Reduce burst count to avoid overlap')
    regions,_ = BENCH['masks'](grid)
    if not all(mask.any() for mask in regions.values()):
        raise ValueError('No common seam')
    valid = (grid[int(not control),...,2]>=.999).all(axis=0)
    maps = np.ascontiguousarray(grid[...,:2])
    for start in np.linspace(.02,length-1.04,count):
        for k,eyes in burst(path,start,steps,w):
            def project(pair):
                return [cv2.remap(img,xy,None,cv2.INTER_LINEAR).astype('f')
                        for img,xy in zip(eyes,pair)]
            left,right = project(maps[int(not control)])
            if k==0:
                shift,n = displacement(left,right,valid)
                anchor = left
            row = dict(start=start,frame=k,elapsed=k/fps,accepted=n,
                       change=float(abs(left-anchor)[regions['belt']].mean()))
            variants = dict(base=measure(left,right,regions),
                            trial=measure(left,warp(right,valid,shift),regions),
                            reverse=measure(left,warp(right,valid,-shift),regions))
            # Compose coordinates before sampling so the trial has the same
            # number of image interpolations as the unmodified projection.
            right_xy = maps[int(not control),1]
            for name,delta in [('direct',shift),('opposite',-shift)]:
                coords = np.stack([warp(right_xy[...,j],valid,delta) for j in (0,1)],axis=2)
                eye = cv2.remap(eyes[1],coords,None,cv2.INTER_LINEAR).astype('f')
                variants[name] = measure(left,eye,regions)
            if not control:
                variants['raw'] = measure(*project(maps[0]),regions)
            for kind,result in variants.items():
                row.update({kind+'_'+key:value for key,value in result.items()})
            yield row


if __name__=='__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('path',type=Path)
    p.add_argument('--x5-control',action='store_true')
    p.add_argument('--count',type=int,default=12)
    args = p.parse_args()
    cv2.setNumThreads(2)
    for i,row in enumerate(evaluate(args.path,args.x5_control,args.count)):
        if not i:
            writer = csv.DictWriter(sys.stdout,fieldnames=row.keys())
            writer.writeheader()
        writer.writerow(row)
        sys.stdout.flush()
