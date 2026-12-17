"""Flag coherent local disparity in the common X6 overlap, in camera coordinates."""
import cv2
import numpy as np


def offsets(left, right, valid):
    """One estimate per degree along the seam. Reject flat and ambiguous peaks."""
    n = len(left)
    # Wrap the zenith. No horizontal wrap across the two ends of the overlap.
    a, b, mask = [np.pad(x, ((16, 16), (0, 0)), mode="wrap") for x in (left, right, valid)]
    out = np.full(n // 10, np.nan)
    for i in range(0, n, 10):
        if not mask[i:i+33, 30:121].all():
            continue
        patch = a[i+6:i+27, 65:86]
        if patch.std() < 5:
            continue
        scores = cv2.matchTemplate(b[i:i+33, 30:121], patch, cv2.TM_CCOEFF_NORMED)
        _, best, _, (x, y) = cv2.minMaxLoc(scores)
        if best < .78 or x in (0, 70) or y in (0, 12):
            continue
        scores[:, max(0, x-4):x+5] = -1
        if best - scores.max() >= .06:
            out[i//10] = (x - 35) / 10
    return out


def hotspots(values):
    """Require three adjacent, same-sign deviations against the frame baseline."""
    good = values[np.isfinite(values)]
    info = dict(matches=len(good), baseline=None, sectors=[])
    if len(good) < 30:
        return info
    baseline = float(np.median(good))
    info["baseline"] = baseline
    d = values - baseline
    for sign in (-1, 1):
        active = d * sign >= .8
        for start in np.flatnonzero(active & ~np.roll(active, 1)):
            span = 1
            while span < len(d) and active[(start+span) % len(d)]:
                span += 1
            if span >= 3:
                peak = max(abs(d[(start+j) % len(d)]) for j in range(span))
                info["sectors"].append([int(start), int((start+span-1) % len(d)), round(float(peak), 2)])
    return info
