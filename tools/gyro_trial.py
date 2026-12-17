"""Prepare field files in native lens order and render paired 8K exports."""
import argparse
from fractions import Fraction
import json
from pathlib import Path
import os
import subprocess as sp
import numpy as np
from seam_temporal import BENCH,burst
from seam_movie import smooth, field_tenths
import cv2

ROOT = Path(__file__).resolve().parents[1]


def prepare(path,out,control,start,seconds):
    out.mkdir(mode=0o700)
    (_,guard,w,_,_),grid = BENCH['maps'](ROOT/'target/debug/examples/seam_maps',path,control)
    if guard!=(0 if control else 5):
        raise ValueError('Expected premium X6 or bare X5')
    a,b = json.loads(sp.check_output(['ffprobe','-v','error','-select_streams','v',
        '-show_entries','stream=width,height,avg_frame_rate,nb_frames,duration,start_time',
        '-of','json',path]))['streams']
    if a!=b or a['width']!=w or a['height']!=w or float(a['start_time'])!=0:
        raise ValueError('Expected synchronized square lenses')
    fps = float(Fraction(a['avg_frame_rate']))
    first = max(0,int(start*fps)-2)
    end = min(int(a['nb_frames']),int((start+seconds)*fps)+4)
    pair = grid[int(not control)]
    valid = (pair[...,2]>=.999).all(axis=0)
    coords = np.ascontiguousarray(pair[...,:2])
    old = None
    for k,eyes in burst(path,max(0,(first-.25)/fps),list(range(end-first)),w):
        samples = [cv2.remap(eye,m,None,cv2.INTER_LINEAR).astype('f') for eye,m in zip(eyes,coords)]
        delta,_ = field_tenths(*samples,valid)
        old = smooth(old,delta,fps)
        np.r_[1,old].astype('<f4').tofile(out/str(first+k))


def render(path,out,start,seconds):
    for name in ('base','adaptive'):
        env = os.environ.copy()
        env.pop('SEAM_FIELDS',None)
        if name=='adaptive':
            env['SEAM_FIELDS'] = str(out/'fields')
        dest = out/(name+'.mp4')
        if dest.exists():
            raise FileExistsError(dest)
        with (out/(name+'.log')).open('w') as log:
            sp.run([ROOT/'target/gyro_trial',path,dest,str(start),str(start+seconds),'0'],
                   env=env,stderr=log,check=True)


if __name__=='__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('path',type=Path)
    p.add_argument('out',type=Path)
    p.add_argument('--x5-control',action='store_true')
    p.add_argument('--start',type=float,required=True)
    p.add_argument('--seconds',type=float,default=1)
    p.add_argument('--stage',choices=['prepare','render','both'],default='both')
    args = p.parse_args()
    cv2.setNumThreads(2)
    if args.stage!='render':
        args.out.mkdir(mode=0o700)
        prepare(args.path,args.out/'fields',args.x5_control,args.start,args.seconds)
    if args.stage!='prepare':
        render(args.path,args.out,args.start,args.seconds)
