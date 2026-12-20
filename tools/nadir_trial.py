"""Compare guarded calibration and a 10–25 degree taper in native stabilized 8K."""
import argparse
import os
from pathlib import Path
import subprocess

from gyro_belt import measure
from gyro_compare import compare

ROOT = Path(__file__).resolve().parents[1]


def render(path, folder, start, seconds):
    folder.mkdir(mode=0o700)
    for name in ('base', 'adaptive'):
        env = os.environ.copy()
        env.pop('NADIR_TRIAL', None)
        if name == 'adaptive':
            env['NADIR_TRIAL'] = '1'
        with (folder/(name+'.log')).open('x') as log:
            subprocess.run([ROOT/'target/nadir_trial', path, folder/(name+'.mp4'),
                            str(start), str(start+seconds), '0'], env=env, stderr=log, check=True)
    compare(folder, ('Premium guard', 'Nadir taper'))
    measure(folder, nadir=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path', type=Path)
    parser.add_argument('folder', type=Path)
    parser.add_argument('--start', type=float, required=True)
    parser.add_argument('--seconds', type=float, default=1)
    args = parser.parse_args()
    if not (args.start >= 0 and 0 < args.seconds <= 30):
        parser.error('use a nonnegative start and 0 < seconds <= 30')
    render(args.path, args.folder, args.start, args.seconds)
