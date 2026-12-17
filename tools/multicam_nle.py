"""Build local, frame-aligned angle media and two editable XML timelines."""
import argparse
import json
from pathlib import Path
import runpy
import subprocess
import xml.etree.ElementTree as ET

render = runpy.run_path(str(Path(__file__).with_name('render-multicam.py')))['render']
add = ET.SubElement


def text(parent, key, value):
    add(parent,key).text = str(value)


def rate(parent):
    node = add(parent,'rate')
    text(node,'timebase',30)
    text(node,'ntsc','FALSE')


def layout(node,w,h):
    props = add(node,'samplecharacteristics')
    rate(props)
    text(props,'width',w)
    text(props,'height',h)
    text(props,'pixelaspectratio','square')
    text(props,'fielddominance','none')


def save(root,path):
    ET.indent(root)
    with path.open('xb') as f:
        ET.ElementTree(root).write(f,encoding='utf-8',xml_declaration=True)


def xml(folder,media,cuts,frames,w,h,audio):
    def seconds(n):
        return f'{n}/30s'

    fc = ET.Element('fcpxml',version='1.10')
    res = add(fc,'resources')
    add(res,'format',id='r1',frameDuration='1/30s',width=str(w),height=str(h))
    for i,path in enumerate(media):
        asset = add(res,'asset',id=f'r{i+2}',name=path.stem,start='0s',duration=seconds(frames),
                    hasVideo='1',format='r1',hasAudio=str(int(audio)))
        add(asset,'media-rep',kind='original-media',src=path.as_uri())
    event = add(add(fc,'library'),'event',name='Multicam')
    seq = add(add(event,'project',name='Camera edit'),'sequence',format='r1',
              duration=seconds(frames),tcStart='0s',tcFormat='NDF')
    spine = add(seq,'spine')

    x = ET.Element('xmeml',version='5')
    seq = add(x,'sequence',id='edit')
    text(seq,'name','Camera edit')
    text(seq,'duration',frames)
    rate(seq)
    av = add(seq,'media')
    video = add(av,'video')
    layout(add(video,'format'),w,h)
    track = add(video,'track')
    known = set()

    def clip(parent,name,i,start,end,kind,channel):
        item = add(parent,'clipitem',id=name)
        text(item,'name',media[i].name)
        text(item,'duration',frames)
        rate(item)
        for key,value in [('start',start),('end',end),('in',start),('out',end)]:
            text(item,key,value)
        f = add(item,'file',id=f'angle-{i+1}')
        if i not in known:
            known.add(i)
            text(f,'name',media[i].name)
            text(f,'pathurl',media[i].as_uri())
            rate(f)
            text(f,'duration',frames)
            contents = add(f,'media')
            layout(add(contents,'video'),w,h)
            if audio:
                text(add(contents,'audio'),'channelcount',2)
        source = add(item,'sourcetrack')
        text(source,'mediatype',kind)
        text(source,'trackindex',channel)

    for n,c in enumerate(cuts):
        i = c['i']
        start = c['frame']
        end = cuts[n+1]['frame'] if n+1<len(cuts) else frames
        if start>=end:
            continue
        add(spine,'asset-clip',name=media[i].stem,ref=f'r{i+2}',start=seconds(start),
            offset=seconds(start),duration=seconds(end-start))
        clip(track,f'video-{n}',i,start,end,'video',1)
    if audio:
        sound = add(av,'audio')
        for channel in (1,2):
            clip(add(sound,'track'),f'audio-{channel}',0,0,frames,'audio',channel)
    save(fc,folder/'Camera-edit.fcpxml')
    save(x,folder/'Camera-edit.xml')


def build(folder,edit,out,master=False):
    import math
    data = json.loads(edit.read_text())
    out = out.resolve()
    out.mkdir(mode=0o700)
    files = []
    specs = []
    for i in range(len(data['keys'])):
        plan = out/f'angle-{i+1}.json'
        plan.write_text(json.dumps(dict(data,cuts=[dict(i=i,t=0)])))
        video = plan.with_suffix('.mov' if master else '.mp4')
        render(folder,plan,video,master,codec='prores' if master else 'h264',resume=master)
        info = json.loads(subprocess.check_output(['ffprobe','-v','error','-of','json',
            '-show_entries','stream=width,height,nb_frames,codec_type',video]))['streams']
        v = next(s for s in info if s['codec_type']=='video')
        specs.append((int(v['nb_frames']),v['width'],v['height'],any(s['codec_type']=='audio' for s in info)))
        files.append(video)
    if len(set(specs))!=1:
        raise ValueError('Inconsistent angles')
    cuts = [dict(frame=math.ceil(c['t']*30-1e-8),i=c['i']) for c in data['cuts']]
    if (not cuts or cuts[0]['frame']!=0 or any(not 0<=c['i']<len(files) or
            not 0<=c['frame']<specs[0][0] for c in cuts) or
            any(b['frame']<a['frame'] for a,b in zip(cuts,cuts[1:]))):
        raise ValueError('Invalid cuts')
    xml(out,files,cuts,*specs[0])


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('folder','edit','output'):
        parser.add_argument(name,type=Path)
    parser.add_argument('--master',action='store_true')
    args = parser.parse_args()
    build(args.folder,args.edit,args.output,args.master)
