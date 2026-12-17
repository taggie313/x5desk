"""Summarize complete five-frame seam bursts without treating anchors as test frames."""
import argparse
from pathlib import Path

import numpy as np


def summarize(path):
    rows = np.atleast_1d(np.genfromtxt(path,names=True,delimiter=','))
    if not len(rows) or len(rows)%5:
        raise ValueError('Incomplete burst')
    groups = rows.reshape(-1,5)
    if (np.any(groups['start']!=groups['start'][:,0:1]) or
            np.any(groups['frame'][:,0]!=0) or np.any(np.diff(groups['frame'])<=0)):
        raise ValueError('Invalid burst order')
    print(f'## {path.stem}\n')
    print('| Comparison | Median reduction | Better | Tied | Worse | Worst reduction |')
    print('|---|---:|---:|---:|---:|---:|')

    def report(label,base,test):
        if np.any(base<=0) or not np.isfinite(base+test).all():
            raise ValueError('Invalid baseline or trial')
        gain = 100*(1-test/base)
        print(f'| {label} | {np.median(gain):+.2f}% | {(gain>.01).sum()} | '
              f'{(abs(gain)<=.01).sum()} | {(gain<-.01).sum()} | {gain.min():+.2f}% |')

    if 'raw_belt' in rows.dtype.names:
        for region in ('belt','bottom'):
            report('Static premium fit, '+region,rows['raw_'+region],rows['base_'+region])
    held = groups[:,1:]
    base = held['base_belt']
    direct = held['direct_belt']
    report('Local correction',base,direct)
    report('At one second',base[:,-1],direct[:,-1])
    report('Reversed correction',base,held['opposite_belt'])
    report('Local correction, bottom',held['base_bottom'],held['direct_bottom'])
    use = groups['direct_belt'][:,0:1]<=.99*groups['base_belt'][:,0:1]
    report(f'1% gate, {use.sum()}/{len(groups)} bursts used',base,np.where(use,direct,base))
    print()


if __name__=='__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('files',type=Path,nargs='+')
    args = p.parse_args()
    print('# Temporal seam check\n')
    print('Positive values mean less detail disagreement. ±0.01% counts as tied. '
          'Static rows include every frame. Local trials exclude the anchor. '
          'The exploratory gate keeps the baseline when anchor improvement is below 1%. '
          'These correlated frames measure overlap error, not final rendered quality.\n')
    for path in args.files:
        summarize(path)
