"""Follow the moving seam in the paired encoded panoramas using actual native poses."""
from contextlib import ExitStack
import argparse
import json
from pathlib import Path
import subprocess as sp

import cv2
import numpy as np
from gyro_compare import inspect,W,H


def belt(rotation):
    # Three columns through the join and controls ten degrees away.
    along = np.arange(3600,dtype='f')[:,None]*np.pi/1800
    cross = np.deg2rad(np.array([[-10,-.05,0,.05,10]],dtype='f'))
    rays = np.stack([np.sin(cross)+0*along,np.sin(along)*np.cos(cross),
                     np.cos(along)*np.cos(cross)],axis=2)
    world = rays@rotation
    u = np.arctan2(-world[:,:,1],world[:,:,0])*(W/(2*np.pi))
    v = np.arctan2(np.hypot(world[:,:,0],world[:,:,1]),world[:,:,2])*((H-1)/np.pi)
    return cv2.convertMaps(u.astype('f'),v.astype('f'),cv2.CV_16SC2)


def samples(folder, *, nadir=False):
    info,poses = inspect(folder,'base')
    if (info,poses)!=inspect(folder,'adaptive'):
        raise ValueError('Different poses')
    values = []
    with ExitStack() as stack:
        readers = [stack.enter_context(sp.Popen(['ffmpeg','-nostdin','-v','error','-xerror',
            '-threads','3','-i',folder/(name+'.mp4'),'-an','-vf','extractplanes=y','-pix_fmt','gray10le',
            '-f','rawvideo','-'],stdout=sp.PIPE)) for name in ('base','adaptive')]
        for k,p in poses:
            xy = belt(np.array(p[:12]).reshape(3,4)[:,:3].T)
            fields = None if nadir else np.fromfile(folder/'fields'/str(k),dtype='<f4')[1:]
            frames = []
            for reader in readers:
                plane = np.frombuffer(reader.stdout.read(W*H*2),'<u2').reshape(H,W)
                frames.append(cv2.remap(plane,*xy,cv2.INTER_LINEAR,borderMode=cv2.BORDER_WRAP))
            values.append((fields,np.array(frames,dtype='f')))
        for reader in readers:
            if reader.stdout.read(1) or reader.wait():
                raise RuntimeError('Unexpected decode length')
    shifts,pixels = zip(*values)
    return info, poses, shifts, np.stack(pixels,axis=1)


def measure(folder, *, nadir=False):
    _, _, shifts, (a,b) = samples(folder, nadir=nadir)
    result = {}
    distance = abs(np.arange(3600)-1800)
    zones = {'all':np.ones(a.shape[:2],bool), 'nadir':distance<=100}
    if nadir:
        zones.update(transition=(distance>100)&(distance<250),side=distance>=250)
    else:
        zones['active'] = abs(np.array(shifts))>=1
    for label,mask in zones.items():
        mask = np.broadcast_to(mask, a.shape[:2])
        if not mask.any():
            continue
        first,second = a[mask],b[mask]
        diff = abs(first-second)
        result[label] = dict(count=int(mask.sum()),join=float(diff[:,2].mean()),
                 control=float(diff[:,[0,4]].mean()),
                 step_base=float(abs(first[:,1]-first[:,3]).mean()),
                 step_trial=float(abs(second[:,1]-second[:,3]).mean()))
    (folder/'belt.json').write_text(json.dumps(result,indent=2))
    print(folder.name,flush=True)


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folders',type=Path,nargs='+')
    for directory in parser.parse_args().folders:
        measure(directory)
