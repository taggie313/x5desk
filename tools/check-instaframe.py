"""Compare original InstaFrame clips from a stationary camera, narrowest first.

Needs FFmpeg, NumPy and OpenCV with SIFT. The result measures relative
image scale for a textured, static scene. It cannot calibrate angular FOV.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

import cv2
import numpy as np


def sample(path):
    cmd = ["ffmpeg", "-v", "error", "-xerror", "-i", str(path.resolve()), "-ss", "1.4",
           "-map", "0:v:0", "-frames:v", "1", "-vf", "scale=480:270:flags=area,format=gray",
           "-f", "rawvideo", "pipe:1"]
    data = subprocess.check_output(cmd)
    if len(data) != 480 * 270:
        raise ValueError("No complete picture at 1.4 seconds")
    return np.frombuffer(data, dtype=np.uint8).reshape(270, 480)


def features(image):
    if np.ptp(image) < 20:
        raise ValueError("Insufficient contrast in sampled picture")
    points, descriptors = cv2.SIFT_create(contrastThreshold=0.016).detectAndCompute(image, None)
    if descriptors is None or len(points) < 12:
        raise ValueError("Insufficient texture")
    return np.array([p.pt for p in points]), descriptors


def compare(a, b):
    src, u = a
    dst, v = b
    pairs = cv2.BFMatcher(cv2.NORM_L2).knnMatch(u, v, k=2)
    good = [m for m, n in pairs if m.distance < 0.76 * n.distance]
    if len(good) < 12:
        raise ValueError("Insufficient matches")
    x = src[[m.queryIdx for m in good]]
    y = dst[[m.trainIdx for m in good]]
    fit, mask = cv2.estimateAffinePartial2D(x, y, ransacReprojThreshold=3)
    if fit is None or mask.sum() < max(12, len(good) / 2):
        raise ValueError("No consistent fit")
    support = x[mask.ravel() != 0].astype(np.float32)
    area = cv2.contourArea(cv2.convexHull(support)) / (480 * 270)
    if area < 0.04:
        raise ValueError("Features concentrated in one small region")
    scale = float(np.linalg.norm(fit[:, 0]))
    if not np.isfinite(scale) or scale <= 0:
        raise ValueError("Invalid scale")
    return dict(scale=round(scale, 4), inliers=int(mask.sum()), matches=len(good),
                support_fraction=round(area, 3))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("clips", type=Path, nargs="+", help="original files in increasing angle order")
    args = parser.parse_args()
    if len(args.clips) < 2:
        parser.error("Provide at least two clips")
    reference = features(sample(args.clips[0]))
    previous = 1.0
    for index, path in enumerate(args.clips[1:], start=2):
        result = compare(reference, features(sample(path)))
        print(json.dumps(dict(clip=index, **result)))
        if result["scale"] >= previous * 0.98:
            raise ValueError("No clear widening between adjacent settings")
        previous = result["scale"]


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError, cv2.error) as error:
        sys.exit(str(error))
