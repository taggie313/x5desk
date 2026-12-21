"""Local-only X6 seam review with synchronized raw/fit renders and diagnostics."""
import argparse
import csv
from pathlib import Path
import runpy
import subprocess

import cv2
import numpy as np

TOOLS = Path(__file__).resolve().parent
BENCH = runpy.run_path(str(TOOLS / "benchmark-seam.py"))
REPORT = runpy.run_path(str(TOOLS / "seam-report.py"))


def crop(eyes, lenses, share):
    # Camera-relative nadir ±20° along seam, ±7.5° across it.
    band = slice(1600, 2001)
    a, b = eyes
    x, y = lenses[:, band, :, 2]
    weight = x * share + y * (1 - share)
    if np.any(weight <= 0):
        raise ValueError("uncovered nadir")
    mix = (a[band] * x * share + b[band] * y * (1 - share)) / weight
    return np.clip(np.rint(mix.T), 0, 255).astype('uint8')


def run(binary, paths, out, samples):
    if samples < 2 or len(set(p.resolve() for p in paths)) != len(paths) or not paths:
        raise ValueError("need distinct originals and at least two samples")
    out.mkdir(mode=0o700)
    cv2.setNumThreads(2)
    gallery = ['<h2>Local nadir renders</h2><p>Recorded on the left, forced Premium fit on the right. '
               'The seam runs horizontally through the centre. These are unstabilized grayscale crops. '
               'The right side is a negative control for bare clips. Keep images private.</p>']
    with (out/'frames.csv').open('x', newline='') as stream:
        writer = None
        for index, path in enumerate(paths, 1):
            _, grid = BENCH['maps'](binary, path)
            share = BENCH['blend'](grid)[2][1600:2001].copy()
            del grid
            pair = []
            images = []

            def observe(name, t, eyes, lenses):
                pair.append(crop(eyes, lenses, share))
                if name == 'fit':
                    file = f'clip-{index:02}-{len(images):03}.png'
                    if not cv2.imwrite(str(out/file), np.hstack(pair)):
                        raise OSError("cannot save seam image")
                    images.append((file, t))
                    pair.clear()

            rows = list(BENCH['benchmark'](binary, path, samples, True, observe))
            if len(images) != samples:
                raise ValueError("incomplete renders")
            if writer is None:
                writer = csv.DictWriter(stream, ['clip', *rows[0]])
                writer.writeheader()
            writer.writerows(dict(clip=index, **row) for row in rows)
            stream.flush()
            guard = 'Premium' if rows[0]['guard'] == 5 else 'Bare'
            gallery.append(f'<section><h2>Clip {index:02} · {guard}</h2>')
            for (file, t), row in zip(images, rows):
                delta = row['fit_bottom_detail'] - row['raw_bottom_detail']
                gallery.append(f'<figure><figcaption>{t:.3f} s · bottom detail error change {delta:+.3f} '
                               f'gray levels</figcaption><img width="802" style="max-width:100%" loading="lazy" '
                               f'src="{file}" alt="Recorded and forced fit seam crops"></figure>')
            gallery.append('</section>')
            print(f'Clip {index} · {guard} · {samples} comparisons', flush=True)
    with (out/'frames.csv').open(newline='') as source:
        html = REPORT['render'](list(csv.DictReader(source)))
    (out/'index.html').write_text(html.removesuffix('</html>') + '\n'.join(gallery) + '</html>')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('clips', type=Path, nargs='+')
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--samples', type=int, default=12)
    parser.add_argument('--binary', type=Path)
    args = parser.parse_args()
    if not args.binary:
        root = TOOLS.parent
        subprocess.run(['cargo', 'build', '--locked', '-p', 'export', '--example', 'seam_maps',
                        '--target-dir', root/'target'], cwd=root, check=True)
        args.binary = root/'target/debug/examples/seam_maps'
    run(args.binary, args.clips, args.out, args.samples)
    print(args.out/'index.html')
