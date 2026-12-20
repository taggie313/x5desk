"""Offline multicam sync. Validate fitted rates between the fitting windows."""
import argparse
import json
from pathlib import Path
import numpy as np
import multicam_fx as fx


def validate(ref, other, seed=0., radius=2.):
    lag, rate, hits = fx.clock(ref, other, seed, radius)
    start = max(0, -seed)
    stop = min(fx.duration(ref), fx.duration(other)-seed)
    # Nine 2s windows train the model. Only measure in the eight gaps.
    centers = np.linspace(start+1, stop-1, 9)
    if centers[1]-centers[0] < 3.2:
        raise ValueError('Need 28 shared seconds for independent validation')
    checks = []
    for t in (centers[1:]+centers[:-1])/2:
        predicted = lag + rate*t
        ref_audio = fx.audio(ref,t-.5,1)
        other_audio = fx.audio(other,predicted-.6,1.2)
        match = fx.locate(ref_audio,other_audio)
        if match:
            residual = match[0] - .1
            checks.append((t, residual, residual+(rate-1)*t))
    if len(checks)<5 or np.ptp(np.array(checks)[:,0]) < .5*(stop-start):
        raise ValueError('Too few independent audio matches')
    _, after, before = np.array(checks).T
    def rms(values):
        return float(np.sqrt(np.mean(values**2))*1000)
    if np.max(abs(after))>.002 or rms(after)>rms(before)+.125:
        raise ValueError('Residual drift or inconsistent audio')
    return dict(lag_ms=1000*lag, rate=rate, ppm=(rate-1)*1e6, fit_hits=hits,
                validation_hits=len(checks), offset_only_rms_ms=rms(before),
                corrected_rms_ms=rms(after), worst_ms=float(np.max(abs(after))*1000))


def plan(files, seeds):
    if len(files)<2 or len(files)!=len(seeds) or seeds[0]!=0 or not np.isfinite(seeds).all():
        raise ValueError('Supply one finite lag per camera starting with zero')
    rows = [validate(files[0],p,seed/1000) for p,seed in zip(files[1:],seeds[1:])]
    lags = [0.]+[r['lag_ms'] for r in rows]
    rates = [1.]+[r['rate'] for r in rows]
    return dict(lags=lags,rates=rates,trims=fx.timing(lags,rates),checks=rows)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('files',type=Path,nargs='+')
    parser.add_argument('--lags',nargs='+',type=float,help='initial offsets in milliseconds')
    parser.add_argument('--edit',type=Path,help='write a new single-cut render-multicam edit')
    args=parser.parse_args()
    try:
        result=plan(args.files,args.lags or [0.]*len(args.files))
        if args.edit:
            edit=dict(version=1,lags=result['lags'],rates=result['rates'],cuts=[dict(t=0,i=0)],
                      keys=[[dict(t=0,pose=[0,0,0,95])] for _ in args.files])
            with args.edit.open('x') as f:
                json.dump(edit,f,indent=2)
        print(json.dumps(result,indent=2))
    except (ValueError,FileExistsError) as exc:
        parser.error(str(exc))
