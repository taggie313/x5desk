"""Convert benchmark-seam.py --diagnostics output to a private offline report."""
import argparse
import csv
from html import escape
from itertools import groupby
import json
from pathlib import Path
from statistics import median

HEADER = """<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>X6 · Seam inspection</title>
<style>
body{background:#101922;color:#eaf3fa;font:16px/1.55 system-ui;margin:4vh auto;max-width:1030px;padding:0 4%}
section{margin:25px 0;background:#1b2937;padding:18px;border-radius:14px;overflow:auto}
h1,h2{margin:0}summary{cursor:pointer;color:#72e9c8}table{width:100%;border-collapse:collapse;
font-variant-numeric:tabular-nums;text-align:right;font-size:14px}td,th{padding:6px;border-bottom:1px solid #384854}
td:first-child,th:first-child{text-align:left}strong,.risk{color:#ffcc88}.low{color:#aebdd1}
</style>
<h1>X6 seam inspection</h1>
<p>Each clip compares the recorded calibration with a forced premium fit on identical frames.
Lower disagreement is better. The selected profile comes from guard metadata. A forced fit on a bare lens is a negative control.</p>
<p>Inspect flagged times for possible near objects. Angles run around the camera seam from the top (0°) through the bottom (180°).
The peak is local displacement relative to the frame median. Motion, occlusion and calibration errors can also cause it.
Sparse matches are inconclusive. No flag cannot rule out a close subject.</p>
<small>Static projection before blending or stabilization · gray levels 0–255 · no distance estimate · clip numbers follow input order</small>"""


def render(rows):
    if not rows:
        raise ValueError("No measurements")
    page = [HEADER]
    for clip, group in groupby(rows, lambda r: int(r["clip"])):
        sample = list(group)
        first = sample[0]
        guard = int(first["guard"])
        chosen = {5: "fit", 0: "raw"}[guard]
        subject = "Premium guards" if guard == 5 else "Bare"
        flagged = [r for r in sample if json.loads(r["sectors"])]
        low = sum(not r["baseline"] for r in sample)
        worst = max(sample, key=lambda r: float(r[chosen+"_belt_detail"]))
        page.append(f"""<section><h2>{clip:02} · {subject}</h2>
        {escape(first['firmware'])} · {int(first['width'])} px per lens · {float(first['fps']):g} fps ·
        selected {chosen} ({int(first['selected_fov'])}°)
        <p><strong>{len(flagged)} flagged</strong> · {low} inconclusive · {len(sample)} sampled.
        Highest selected seam detail error at {float(worst['seconds']):.3f} s.</p>
        <table><tr><th>Median per frame</th><th>Raw</th><th>Fit</th><th>Fit wins</th></tr>""")
        for k, title in [('belt_mae','Seam MAE'), ('belt_detail','Seam detail'),
                         ('bottom_mae','Bottom MAE'), ('bottom_detail','Bottom detail')]:
            a, b = [[float(r[p+"_"+k]) for r in sample] for p in ('raw', 'fit')]
            wins = sum(y < x for x, y in zip(a, b))
            page.append(f'<tr><td>{title}</td><td>{median(a):.2f}</td><td>{median(b):.2f}</td>'
                        f'<td>{wins}/{len(a)}</td></tr>')
        page.append(f"""</table><p>Selected mask holes {int(first[chosen+'_holes'])} ·
        common coverage {float(first['common_pct']):g}% · maximum bottom weight loss
        {float(first[chosen+'_bottom_loss_pct']):g}% before normalization.</p>
        <details><summary>Inspect timestamps and possible parallax</summary>
        <table><tr><th>Seconds</th><th>Matches / 360</th><th>Median shift</th>
        <th>Selected MAE</th><th>Sector and peak</th></tr>""")
        for r in sample:
            sectors = json.loads(r["sectors"])
            desc = ", ".join(f"{int(a)}–{int(b)}° ({float(d):.1f}°)" for a,b,d in sectors)
            shift = f"{float(r['baseline']):+.2f}°" if r['baseline'] else "—"
            style = "risk" if sectors else "low" if not r["baseline"] else ""
            result = desc or ("No flag" if r["baseline"] else "Inconclusive")
            page.append(f"""<tr class="{style}"><td>{float(r['seconds']):.3f}</td>
            <td>{int(r['matches'])}</td><td>{shift}</td>
            <td>{float(r[chosen+'_belt_mae']):.2f}</td><td>{result}</td></tr>""")
        page.append("</table></details></section>")
    return "\n".join(page)+"</html>"


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with args.csv.open(newline="") as f:
        report = render(list(csv.DictReader(f)))
    with args.output.open("x", encoding="utf8") as f:
        f.write(report)
