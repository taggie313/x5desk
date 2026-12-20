"""Verify native gyro renders and sample matched views of the actual encoded seam."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import subprocess as sp

import cv2
import numpy as np

W,H = 7680,3840


def inspect(folder,name):
    poses = []
    for line in (folder/(name+'.log')).read_text().splitlines():
        if line.startswith('GYRO '):
            _,k,values = line.split(' ',2)
            poses.append((int(k),json.loads(values)))
    info = json.loads(sp.check_output(['ffprobe','-v','error','-select_streams','v:0',
        '-show_entries','stream=width,height,pix_fmt,nb_frames,avg_frame_rate',
        '-of','json',folder/(name+'.mp4')]))['streams'][0]
    if (info['width'],info['height'],info['pix_fmt'])!=(W,H,'yuv420p10le'):
        raise ValueError(info)
    if not poses or int(info['nb_frames'])!=len(poses):
        raise ValueError((len(poses),info))
    return info,poses


def remap(rotation,angle):
    # Invert the native tpl shader rotation. Hold this projection fixed for playback.
    y,x = np.mgrid[-240:240,-240:240].astype('f')
    scale = W/(2*np.pi)
    a = np.deg2rad(angle)
    rays = np.stack([x/scale,np.sin(a)+y/scale*np.cos(a),np.cos(a)-y/scale*np.sin(a)],axis=2)
    world = rays@rotation
    u = np.arctan2(-world[:,:,1],world[:,:,0])*scale
    v = np.arctan2(np.hypot(world[:,:,0],world[:,:,1]),world[:,:,2])*(H-1)/np.pi
    return cv2.convertMaps(u.astype('f'),v.astype('f'),cv2.CV_16SC2)


def compare(folder, labels=("Native", "Smoothed warp")):
    info,poses = inspect(folder,'base')
    if (info,poses)!=inspect(folder,'adaptive'):
        raise ValueError('Different frame timing or pose')
    rot = np.array([np.array(p[:12]).reshape(3,4)[:,:3].T for k,p in poses])
    if not np.allclose(rot@rot.transpose(0,2,1),np.eye(3),atol=1e-5):
        raise ValueError('Invalid rotation')
    deg = np.rad2deg(np.arccos(np.clip(((rot@rot[0].T).trace(axis1=1,axis2=2)-1)/2,-1,1)))
    stats = dict(info,first=poses[0][0],last=poses[-1][0],rotation_deg=float(deg.max()),
                 rolling=sum(int(p[15]!=0) for k,p in poses))
    if stats['last']-stats['first']+1!=len(poses) or stats['rolling']!=len(poses):
        raise ValueError('Frame gap or inactive rolling-shutter correction')
    if stats['rotation_deg']<.001:
        raise ValueError('Static pose')
    maps = [remap(rot[len(rot)//2],angle) for angle in (90,180,270)]
    before = None
    changes,delta = [],[]
    with ExitStack() as stack:
        readers = [stack.enter_context(sp.Popen(['ffmpeg','-nostdin','-v','error','-xerror',
            '-threads','3','-i',folder/(name+'.mp4'),'-an','-vf','extractplanes=y','-pix_fmt','gray10le',
            '-f','rawvideo','-'],stdout=sp.PIPE)) for name in ('base','adaptive')]
        enc = stack.enter_context(sp.Popen(['ffmpeg','-nostdin','-v','error','-n','-f','rawvideo',
            '-pix_fmt','gray','-s','1440x960','-r',info['avg_frame_rate'],'-i','-','-c:v','libx264',
            '-pix_fmt','yuv420p','-crf','13','-preset','veryfast',folder/'compare.mp4'],stdin=sp.PIPE))
        for k,p in poses:
            frames = []
            for reader in readers:
                plane = np.frombuffer(reader.stdout.read(W*H*2),'<u2').reshape(H,W)
                frames.append(np.stack([cv2.remap(plane,*xy,cv2.INTER_LINEAR,borderMode=cv2.BORDER_WRAP)
                                        for xy in maps]))
            views = np.stack(frames).astype('f')
            delta.append(abs(views[1]-views[0]).mean(axis=(1,2)))
            if before is not None:
                changes.append(abs(views-before).mean(axis=(2,3)))
            before = views
            image = np.vstack([np.hstack(v) for v in views])
            screen = np.clip((image-64)*255/876,0,255).astype('uint8')
            for y,label in zip((28,508),labels):
                cv2.putText(screen,label,(12,y),0,.65,0,4)
                cv2.putText(screen,label,(12,y),0,.65,255,1)
            enc.stdin.write(screen.tobytes())
        enc.stdin.close()
        for reader in readers:
            if reader.stdout.read(1) or reader.wait():
                raise RuntimeError('Unexpected decode length')
        if enc.wait():
            raise RuntimeError('Comparison encode failed')
    base,trial = np.mean(changes,axis=0)
    stats.update(temporal_pct=(100*(trial/base-1)).tolist(),difference_10bit=np.mean(delta,axis=0).tolist())
    (folder/'stats.json').write_text(json.dumps(stats,indent=2))
    print(folder.name,stats)


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folders',type=Path,nargs='+')
    for directory in parser.parse_args().folders:
        compare(directory)
