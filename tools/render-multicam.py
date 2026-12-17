"""Render a saved multicam edit at review resolution with camera 1 audio."""
import argparse
import hashlib
import sys
import multicam_fx as fx
from functools import lru_cache
import json
import math
import tempfile
import os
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
def lookup(w, h, angles, pano, width=960, lens=()):
    yaw, pitch, roll, fov = np.deg2rad(angles)
    height = width*9//16
    y,x = np.ogrid[:height, :width]
    y,x = y.astype(np.float32),x.astype(np.float32)
    scale = np.float32(math.tan(fov/2) / (width/2))
    x,y = (x+.5-width/2)*scale, (height/2-.5-y)*scale
    c,s = math.cos(roll), math.sin(roll)
    x,y = x*c-y*s, x*s+y*c
    if pano:
        c,s = math.cos(pitch), math.sin(pitch)
        z,y = c-s*y, s+c*y
        u = (np.arctan2(x,z)+float(yaw))/(2*math.pi)+.5
        v = .5-np.arctan2(y,np.hypot(x,z))/math.pi
        v = np.clip(v,.5/h,1-.5/h)
    elif lens:
        u,v = fx.project(x+float(yaw),-y-float(pitch),lens)
    else:
        u = .5+.5*(x+float(yaw))
        v = .5-.5*(y+float(pitch))*w/h
    return cv2.convertMaps((u*w-.5).astype('f'), (v*h-.5).astype('f'), cv2.CV_16SC2)


def flat_frames(path, a, rate, angles, pano, lens, pipe):
    cap = cv2.VideoCapture(str(path))
    fps = cap.get(cv2.CAP_PROP_FPS)
    if not cap.isOpened() or fps<=0:
        raise ValueError('Unavailable source')
    w,h,total = (int(cap.get(k)) for k in (cv2.CAP_PROP_FRAME_WIDTH,cv2.CAP_PROP_FRAME_HEIGHT,
                                           cv2.CAP_PROP_FRAME_COUNT))
    cap.release()
    # OpenCV VideoCapture would quantize Main 10 to 8 bits before projection.
    indices = [min(total-1,round((a+k*rate/30)*fps)) for k in range(len(angles))]
    first = indices[0]
    decode = ['ffmpeg','-v','error','-nostdin','-xerror','-ss',str(max(0,(first-.25)/fps)),
              '-noautorotate','-i',path,'-map','0:v:0','-frames:v',str(indices[-1]-first+1),
              '-fps_mode','passthrough','-pix_fmt','bgr48le','-f','rawvideo','-']
    with subprocess.Popen(decode,stdout=subprocess.PIPE) as dec:
        try:
            current = first-1
            for wanted,angle in zip(indices,angles):
                while current<wanted:
                    data = dec.stdout.read(w*h*6)
                    if len(data)!=w*h*6:
                        raise ValueError('Truncated source')
                    current+=1
                image = np.frombuffer(data,'<u2').reshape(h,w,3)
                maps = lookup(w,h,angle,pano,3840,lens)
                view = cv2.remap(image,*maps,cv2.INTER_LINEAR,
                    borderMode=cv2.BORDER_WRAP if pano else cv2.BORDER_CONSTANT)
                pipe.write(view.tobytes())
        finally:
            dec.stdout.close()
        if dec.wait():
            raise RuntimeError('Source decoder failed')


def shots(cuts,frames):
    for n,cut in enumerate(cuts):
        start = math.ceil(cut['t']*30-1e-8)
        end = math.ceil(cuts[n+1]['t']*30-1e-8) if n+1<len(cuts) else frames
        for j in range(start,end,900):
            yield cut['i'],j,min(j+900,end)


def verify(video,frames):
    count = subprocess.check_output(['ffprobe','-v','error','-select_streams','v:0',
            '-show_entries','stream=nb_frames','-of','csv=p=0',video])
    if int(count)!=frames:
        raise ValueError('Frame count mismatch')


def master_render(folder,sources,trims,cuts,keys,frames,out,rates,codec,bitrate,mic,offset,resume):
    records = json.loads((folder/'originals.json').read_text())
    paths = [Path(r['path']).resolve(strict=True) for r in records]
    if len(paths)!=len(sources):
        raise ValueError('Source count changed')
    for path,record in zip(paths,records):
        if (path.stat().st_size,path.stat().st_mtime_ns)!=(record['size'],record['modified']):
            raise ValueError(f'Original changed: {path.name}')
    helper = Path(__file__).resolve().parent/'multicam_view'
    if not helper.exists():
        helper = Path(__file__).resolve().parents[1]/'target/debug/examples/multicam_view'
    tracks = [json.loads(subprocess.check_output(['ffprobe','-v','error','-select_streams','v',
              '-show_entries','stream=duration,width,height','-of','json',p]))['streams'] for p in paths]
    ff = ['ffmpeg','-nostdin','-v','error','-xerror','-n']
    if out.exists():
        raise FileExistsError(out)
    if bitrate and (codec not in ('h264','hevc10') or not 1<=bitrate<=500):
        raise ValueError('Bitrate requires H.264 or HEVC and 1–500 Mbps')
    audio,skip,speed = paths[0],trims[0],1.
    if mic:
        if offset is None:
            offset,speed,hits = fx.clock(paths[0],mic)
            print(f'Mic offset {offset:.6f}s, rate {speed:.8f}, {hits}/9 windows')
        audio,skip = mic,offset+trims[0]*speed
        if skip<0 or skip+frames*speed/30>fx.duration(mic)+.04:
            raise ValueError('Microphone does not cover the full edit')
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        tmp = Path(tmp)
        cache = folder/'.render-cache' if resume else tmp
        cache.mkdir(exist_ok=True,mode=0o700)
        segments = []
        for i,start,stop in shots(cuts,frames):
            a = trims[i]+start*rates[i]/30
            b = min(trims[i]+stop*rates[i]/30,float(tracks[i][0]['duration']))
            pano = sources[i]['pano']
            lens = tuple(sources[i].get('lens') or ())
            rgb = sources[i].get('rgb',[1,1,1])
            angles = [pose(keys[i],j/30,pano) for j in range(start,stop)]
            spec = [records[i],a,b,angles,pano,lens,rgb,rates[i],helper.stat().st_mtime_ns]
            digest = hashlib.sha256(json.dumps(spec).encode()+Path(__file__).read_bytes()+
                                    Path(fx.__file__).read_bytes()).hexdigest()
            segment = cache/(digest+'.mov')
            segments.append(segment)
            if segment.exists():
                verify(segment,stop-start)
                print('Reusing',start,stop,flush=True)
                continue
            print(f'Camera {i+1}, frames {start}–{stop-1}',flush=True)
            part = tmp/'building.mov'
            filters = []
            dual = len(tracks[i])==2
            if dual:
                native = tmp/'native.mp4'
                # The native callback is indexed in source seconds.
                seq = ''.join(' '.join(map(str,pose(keys[i],start/30+j/(30*rates[i]),pano)))+'\n'
                              for j in range(math.ceil((b-a)*30)+1))
                subprocess.run([helper,paths[i],native,str(a),str(b),'3840'],input=seq,text=True,check=True)
                inputs = ['-i',native]
                filters.extend([f'setpts=(PTS-STARTPTS)/{rates[i]}','fps=30','tpad=stop_mode=clone:stop=2'])
            else:
                inputs = ['-f','rawvideo','-pix_fmt','bgr48le','-s','3840x2160','-r','30','-i','-']
            if rgb!=[1,1,1]:
                r,g,blue = map(float,rgb)
                filters.append('format=gbrp16le')
                filters.append(f'colorchannelmixer=rr={r}:gg={g}:bb={blue}')
            filters.append('format=yuv422p10le')
            cmd = ff+inputs+['-an','-vf',','.join(filters),'-frames:v',str(stop-start),
                             '-c:v','prores_ks','-profile:v','3','-threads','6',part]
            if dual:
                subprocess.run(cmd,check=True)
                native.unlink()
            else:
                with subprocess.Popen(cmd,stdin=subprocess.PIPE) as enc:
                    flat_frames(paths[i],a,rates[i],angles,pano,lens,enc.stdin)
                    enc.stdin.close()
                    if enc.wait():
                        raise RuntimeError('Shot encoder failed')
            verify(part,stop-start)
            os.replace(part,segment)
        # Only generated hexadecimal names enter the concat manifest.
        with tempfile.TemporaryDirectory(dir=cache) as job:
            manifest = Path(job)/'shots.txt'
            manifest.write_text(''.join(f'file ../{s.name}\n' for s in segments))
            inputs = ff+['-f','concat','-safe','0','-i',manifest]
            if codec=='png':
                seqdir = tmp/'frames'
                seqdir.mkdir()
                subprocess.run(inputs+['-an','-pix_fmt','rgb48be',seqdir/'%08d.png'],check=True)
                if len(list(seqdir.glob('*.png')))!=frames:
                    raise ValueError('Incomplete image sequence')
                seqdir.rename(out)
                return
            opts = {'prores':['-c:v','copy'],'hevc10':['-c:v','libx265','-pix_fmt','yuv420p10le',
                    '-tag:v','hvc1'],'h264':['-c:v','libx264','-pix_fmt','yuv420p']}[codec]
            if codec!='prores':
                opts += ['-preset','veryfast']+(['-b:v',f'{bitrate}M'] if bitrate else ['-crf','16'])
            result = tmp/('master.mov' if codec=='prores' else 'master.mp4')
            subprocess.run(inputs+['-ss',str(skip),'-i',audio,'-map','0:v','-map','1:a:0' if mic else '1:a:0?',
                '-t',str(frames/30),*opts,'-af',f'atempo={speed},apad' if speed!=1 else 'apad',
                '-c:a','pcm_s24le' if codec=='prores' else 'aac','-ac','2','-movflags','+faststart',result],
                check=True)
            verify(result,frames)
            os.link(result,out)


def render(folder, edit, out, master=False, codec='h264', bitrate=None, mic=None, offset=None, resume=False):
    data = json.loads(edit.read_text())
    sources = json.loads((folder/'sources.json').read_text())
    n = len(sources)
    lags, keys, cuts = (data[k] for k in ['lags','keys','cuts'])
    if (data['version'] != 1 or len(lags) != n or len(keys) != n or
            not all(map(math.isfinite,lags)) or lags[0] != 0 or cuts[0]['t'] != 0 or
            any(type(c['i']) is not int or not 0 <= c['i'] < n for c in cuts)):
        raise ValueError('Invalid camera list or cuts')
    rates = data.get('rates',[i.get('rate',1) for i in sources])
    trims = fx.timing(lags,rates)
    files = [folder/f'camera-{i+1}.mp4' for i in range(n)]
    readers = [cv2.VideoCapture(str(p)) for p in files]
    if not all(r.isOpened() and abs(r.get(cv2.CAP_PROP_FPS)-30)<.001 for r in readers):
        raise ValueError('Missing or invalid proxy')
    frames = min(round((r.get(cv2.CAP_PROP_FRAME_COUNT)-30*t)/rate) for r,t,rate in zip(readers,trims,rates))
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
    if master:
        for r in readers:
            r.release()
        return master_render(folder,sources,trims,cuts,keys,frames,out,rates,codec,bitrate,mic,offset,resume)
    cmd = ['ffmpeg','-v','error','-nostdin','-n','-f','rawvideo','-s','960x540',
           '-pix_fmt','bgr24','-r','30','-i','-','-ss',str(trims[0]),'-i',files[0],
           '-map','0:v','-map','1:a:0?','-t',str(frames/30),'-c:v','libx264',
           '-preset','veryfast','-crf','18','-pix_fmt','yuv420p','-c:a','aac',out]
    with subprocess.Popen(cmd,stdin=subprocess.PIPE) as enc:
        current = [-1]*len(readers)
        for j in range(frames):
            t = j/30
            i = next(c['i'] for c in reversed(cuts) if c['t']<=t)
            target = min(int(readers[i].get(cv2.CAP_PROP_FRAME_COUNT))-1,round(30*trims[i]+j*rates[i]))
            if target-current[i]>30:
                readers[i].set(cv2.CAP_PROP_POS_FRAMES,target)
                current[i] = target-1
            while current[i]<target:
                if not readers[i].grab():
                    raise RuntimeError('Early end of proxy')
                current[i]+=1
            ok, frame = readers[i].retrieve()
            if not ok:
                raise RuntimeError('Frame unavailable')
            h,w = frame.shape[:2]
            pano = sources[i]['pano']
            xy = lookup(w,h,pose(keys[i],t,pano),pano)
            image = cv2.remap(frame,*xy,cv2.INTER_LINEAR,
                              borderMode=cv2.BORDER_WRAP if pano else cv2.BORDER_CONSTANT)
            if 'rgb' in sources[i]:
                image = cv2.transform(image,np.diag(sources[i]['rgb'][::-1]))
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
    parser.add_argument('--master',action='store_true')
    parser.add_argument('--codec',choices=['h264','hevc10','prores','png'],default='h264')
    parser.add_argument('--mbps',type=int)
    parser.add_argument('--mic',type=Path)
    parser.add_argument('--mic-offset',type=float,help='Mic time minus camera 1 time in seconds')
    parser.add_argument('--resume',action='store_true')
    parser.add_argument('--background',action='store_true')
    args = parser.parse_args()
    if not args.master and (args.mic or args.resume or args.mbps or args.codec!='h264'):
        parser.error('Finishing options require --master')
    if args.mic_offset is not None and not args.mic:
        parser.error('--mic-offset requires --mic')
    if args.master and args.codec!='png' and args.output.suffix.lower()!=('.mov' if args.codec=='prores' else '.mp4'):
        parser.error('Use .mov for ProRes and .mp4 for H.264 or HEVC')
    if args.background:
        log = args.output.with_name(args.output.name+'.log')
        with log.open('x') as f:
            proc = subprocess.Popen([sys.executable,'-u',__file__,*[a for a in sys.argv[1:] if a!='--background']],
                start_new_session=True,stdin=subprocess.DEVNULL,stdout=f,stderr=subprocess.STDOUT)
        print(f'PID {proc.pid}, log {log}')
        sys.exit()
    cv2.setNumThreads(3)
    render(args.folder,args.edit,args.output,args.master,args.codec,args.mbps,args.mic,args.mic_offset,args.resume)
    print('Finished',args.output)
