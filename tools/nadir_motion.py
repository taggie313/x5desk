"""Measure the encoded nadir step by angular speed without fitting on the test clips."""
from argparse import ArgumentParser
from fractions import Fraction
from pathlib import Path
import csv
import sys

import numpy as np

from gyro_belt import samples


def speeds(poses, fps):
    """Degrees/s from consecutive rotations. Frame zero has no incoming interval."""
    rotations = np.array([values[:12] for _, values in poses]).reshape(-1, 3, 4)[:, :, :3]
    relative = rotations[1:] @ rotations[:-1].transpose(0, 2, 1)
    skew = relative - relative.transpose(0, 2, 1)
    sine = np.linalg.norm(skew, axis=(1, 2)) / np.sqrt(8)
    cosine = (np.trace(relative, axis1=1, axis2=2) - 1) / 2
    return np.degrees(np.arctan2(sine, cosine)) * fps


def rows(folder):
    info, poses, _, pixels = samples(folder, nadir=True)
    speed = speeds(poses, float(Fraction(info['avg_frame_rate'])))
    center = pixels[:, 1:, 1700:1901]
    steps = abs(center[..., 1] - center[..., 3]).mean(axis=2)
    if steps.shape != (2, len(speed)):
        raise ValueError("unmatched samples")
    for (index, _), velocity, a, b in zip(poses[1:], speed, *steps):
        yield folder.name, index, velocity, a, b


if __name__ == '__main__':
    parser = ArgumentParser(description=__doc__)
    parser.add_argument('folders', type=Path, nargs='+')
    writer = csv.writer(sys.stdout)
    writer.writerow(('window', 'frame', 'deg_s', 'premium_step', 'taper_step'))
    for folder in parser.parse_args().folders:
        writer.writerows(rows(folder))
