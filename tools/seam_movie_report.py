"""Compare decoded split-screen movies and their pre-encode measurements."""
from pathlib import Path
import argparse

import cv2
import numpy as np


def summary(folder):
    data = np.atleast_1d(np.genfromtxt(folder/'metrics.csv',names=True,delimiter=','))
    cap = cv2.VideoCapture(str(folder/'comparison.mp4'))
    if not cap.isOpened():
        raise ValueError('Missing comparison')
    temporal = []
    step = []
    old = None
    for row in data:
        ok,img = cap.read()
        if not ok or img.shape!=(960,1440,3):
            raise ValueError('Unexpected comparison dimensions or length')
        # Central 40 pixels of each view, clear of labels and window cuts.
        luma = cv2.cvtColor(img,cv2.COLOR_BGR2GRAY).astype('f')
        strips = luma.reshape(2,480,3,480)[:,48:432,:,220:260]
        if row['frame'] and old is not None:
            temporal.append(abs(strips-old).mean(axis=(1,3)))
        step.append(abs(strips[:,:,:,20]-strips[:,:,:,19]).mean(axis=1))
        old = strips
    if cap.grab():
        raise ValueError('Unexpected extra frames')
    cap.release()
    def percent(a,b):
        return round(100*(np.nanmean(b)/np.nanmean(a)-1),2)
    def compare(metric,first='base',second='smooth'):
        return percent(data[first+'_'+metric],data[second+'_'+metric])
    print(f'## {folder.name} ({len(data)} frames)\n')
    print('| Measurement | Change |\n|---|---:|')
    for metric in ('side_mismatch','bottom_mismatch','side_edge','bottom_edge'):
        print(f'| {metric} | {compare(metric):+.2f}% |')
    print(f'| Warp change vs instant | {compare("warp_change","instant"):+.2f}% |')
    print(f'| Peak slope vs instant | {data["smooth_slope"].max():.3f} vs {data["instant_slope"].max():.3f} |')
    for label,values in [('Decoded temporal change',temporal),('Decoded centre step',step)]:
        a,b = np.stack(values,axis=1)
        for name,idx in [('sides',[0,2]),('bottom',[1])]:
            print(f'| {label}, {name} | {percent(a[:,idx],b[:,idx]):+.2f}% |')
    print()


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folders',type=Path,nargs='+')
    print('# Seam comparison\n')
    print('Relative changes of means. Negative means less of the named quantity. '
          'Warp change and slope compare smoothed and instantaneous corrections. '
          'Other changes compare adaptive and recorded-calibration renders. '
          'Decoded temporal change includes real motion. The centre step measures '
          'brightness jumps across the seam and includes natural edges.\n')
    for folder in parser.parse_args().folders:
        summary(folder)
