"""Build a self-contained local multicamera editing page with 30 fps review proxies."""
import argparse
import multicam_fx as fx
import tempfile
import base64
import json
from pathlib import Path
import runpy
import shutil
import subprocess as sp

import cv2
import numpy as np

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
PAIR = runpy.run_path(str(HERE / 'dual-camera.py'))
FF = ['ffmpeg', '-nostdin', '-v', 'error', '-xerror']
ENCODE = ['-c:v', 'libx264', '-preset', 'veryfast', '-g', '15', '-crf', '18',
          '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-ac', '2', '-movflags', '+faststart']


def proxy(src, dst, master=False):
    src = src.resolve(strict=True)
    tracks = json.loads(sp.check_output(['ffprobe', '-v', 'error', '-select_streams', 'v',
        '-show_entries', 'stream=width,height,duration,start_time', '-of', 'json', src]))['streams']
    if len(tracks) not in (1, 2) or any(float(t['start_time']) != 0 for t in tracks):
        raise ValueError('Expected one or two video tracks starting at zero')
    w, h = tracks[0]['width'], tracks[0]['height']
    if len(tracks) == 1:
        pano = w == h * 2
        scale = '1024:512' if pano else '960:-2'
        sp.run(FF+['-i', src, '-map', '0:v:0', '-map', '0:a:0?', '-vf',
                   'fps=30,scale='+scale, *ENCODE, dst], check=True)
        return pano
    if w != h or tracks[0] != tracks[1]:
        raise ValueError('Dual tracks must be matching square lenses')
    if master:
        with tempfile.TemporaryDirectory(dir=dst.parent) as tmp:
            pano = Path(tmp)/'sphere.mp4'
            sp.run([ROOT/'target/debug/examples/multicam_view', src, pano,
                    '0', tracks[0]['duration'], '0'], check=True)
            return proxy(pano, dst)
    raw = sp.check_output([ROOT/'target/debug/examples/monitor_map', src])
    grid = np.frombuffer(raw, '<f4').reshape(512, 1024, 6)
    maps = [np.ascontiguousarray(grid[:, :, i:i+2]) for i in (0, 3)]
    weights = [np.ascontiguousarray(grid[:, :, i]) for i in (2, 5)]
    if not np.isfinite(grid).all() or np.any(weights[0]+weights[1] <= 0):
        raise ValueError('Incomplete lens coverage')
    graph = ('[0:v:0]scale=1024:1024[a];[0:v:1]scale=1024:1024[b];'
             '[a][b]vstack=shortest=1,fps=30,format=bgr24[out]')
    with sp.Popen(FF+['-i',src,'-filter_complex',graph,'-map','[out]','-f','rawvideo','-'],
                  stdout=sp.PIPE) as dec, sp.Popen(FF+['-f','rawvideo','-pix_fmt','bgr24',
                  '-s','1024x512','-r','30','-i','-', '-i',src,'-map','0:v','-map','1:a:0?',
                  *ENCODE,dst], stdin=sp.PIPE) as enc:
        try:
            while data := dec.stdout.read(2048*1024*3):
                eyes = np.frombuffer(data,np.uint8).reshape(2,1024,1024,3)
                a,b = [cv2.remap(eye,m,None,cv2.INTER_LINEAR) for eye,m in zip(eyes,maps)]
                enc.stdin.write(cv2.blendLinear(a,b,*weights).tobytes())
        finally:
            dec.stdout.close()
            enc.stdin.close()
        if dec.wait() or enc.wait():
            raise RuntimeError('Proxy conversion failed')
    return True


def from_log(paths, log):
    if len(paths) != 2:
        raise ValueError("Use an X5 and X6 original, in that order")
    text = log.read_text()
    PAIR['verify_originals'](text, paths, ROOT/'target/debug/examples/dual_usb')
    report = PAIR['replay'](text, lambda: PAIR['match_audio'](paths))
    label = 'Audio' if 'audio_fallback' in report else 'Media clock estimate'
    return [report['estimate']['x5_minus_x6_us']/1000], label


def prepare(paths, offsets, folder, label='Manual', master=False, rectify=()):
    if not 2 <= len(paths) <= 8:
        raise ValueError('Choose 2–8 videos')
    if offsets is not None and (len(offsets) != len(paths)-1 or not np.isfinite(offsets).all()):
        raise ValueError('Enter one finite signed millisecond offset per additional camera')
    folder.mkdir(mode=0o700)
    items = []
    for i, src in enumerate(paths):
        lag, method = 0, 'Reference'
        if i:
            if offsets is not None:
                lag, method = offsets[i-1], label
            else:
                try:
                    match = PAIR['match_audio']([paths[0],src])
                    lag = match['audio_x5_minus_x6_us']/1000
                    method = f"Audio · {match['agreeing_seconds']}/{match['checked_seconds']} s"
                except (ValueError, sp.CalledProcessError):
                    method = 'Unaligned'
        path = folder/f'camera-{i+1}.mp4'
        lens = None
        if i+1 in rectify:
            lens = fx.geometry(ROOT/'target/debug/examples/x6_freeframe',src)
            fx.rectify(src,path,lens)
            pano = False
        else:
            pano = proxy(src,path,master)
        print(path.name, method, lag, flush=True)
        items.append(dict(file=path.name, pano=pano, lens=lens, lag=lag, method=method))
    if master:
        # Original paths stay separate from the portable HTML.
        originals = [dict(path=str(p.resolve()), size=p.stat().st_size,
                          modified=p.stat().st_mtime_ns) for p in paths]
        (folder/'originals.json').write_text(json.dumps(originals,indent=2))
    (folder/'sources.json').write_text(json.dumps(items,indent=2))


def page(folder,disk=False):
    for name in ('multicam_fx.py','render-multicam.py', 'export-multicam.command'):
        shutil.copy2(HERE/name,folder/name)
    items = json.loads((folder/'sources.json').read_text())
    for i,item in enumerate(items,1):
        if disk:
            item['bytes'] = (folder/f'camera-{i}.mp4').stat().st_size
            continue
        item['data'] = base64.b64encode((folder/f'camera-{i}.mp4').read_bytes()).decode()
    if (folder/'originals.json').exists():
        shutil.copy2(ROOT/'target/debug/examples/multicam_view',folder/'multicam_view')
        shutil.copy2(HERE/'export-master.command',folder/'export-master.command')
    html = (HERE/'multicam.html').read_text().replace('/*TRACKING*/',(HERE/'multicam-track.js').read_text())
    (folder/'index.html').write_text(html.replace('/*SOURCES*/[]', json.dumps(items).replace('<','\\u003c')))


if __name__ == '__main__':
    cv2.setNumThreads(3)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    parser.add_argument('videos', type=Path, nargs='*')
    parser.add_argument('--master', action='store_true', help='Stabilize dual-lens proxies and enable original export')
    parser.add_argument('--rectify',type=int,action='append',default=[],help='X6 FreeFrame camera number')
    for flag in ('disk','drift','color'):
        parser.add_argument('--'+flag,action='store_true')
    group = parser.add_mutually_exclusive_group()
    group.add_argument('--log', type=Path)
    group.add_argument('--offset-ms', nargs='+', type=float)
    args = parser.parse_args()
    if args.videos:
        offsets, label = from_log(args.videos, args.log) if args.log else (args.offset_ms, 'Manual')
        prepare(args.videos, offsets, args.folder, label, args.master, args.rectify)
    if args.drift or args.color:
        fx.analyze(args.folder,args.drift,args.color)
    page(args.folder,args.disk)
