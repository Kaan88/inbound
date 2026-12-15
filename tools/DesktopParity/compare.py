"""Compare desktop captures with Pillow: python tools/DesktopParity/compare.py [ID ...]

MAE averages absolute RGB channel errors (0..255). Thresholds and heatmaps
use the largest absolute channel error per pixel. Drift is diagnostic;
missing, unreadable or differently sized captures fail the run.
"""

import argparse
import json
from statistics import median
from pathlib import Path
import re
import sys

from PIL import Image, ImageChops, ImageOps, ImageStat


ROOT = Path(__file__).resolve().parents[2] / "artifacts" / "desktop-parity"


def main_zones(layout, width, height):
    # PNG-only fixtures use the main-http proportions. Reference DOM boxes
    # account for banners above the workspace and closed inspectors.
    left, right = round(width * 196 / 1600), round(width * 1180 / 1600)
    top, bottom = round(height * 46 / 1000), round(height * 972 / 1000)
    if layout.exists():
        elements = json.loads(layout.read_text(encoding="utf-8"))["elements"]
        pane = next((e for e in elements if "main-pane" in (e["class"] or "").split()), None)
        if pane is None:
            raise ValueError(f"missing main-pane in {layout}")
        x, y, w, h = pane["box"]
        scale = width / 1600
        left, top, right, bottom = (round(v * scale) for v in (x, y, x + w, y + h))
    if not (0 <= left < right <= width and 0 <= top < bottom <= height):
        raise ValueError(f"invalid workspace bounds for {width}x{height}")
    return {
        "rail": (0, top, left, bottom),
        "command": (0, 0, width, top),
        "content": (left, top, right, bottom),
        "inspector": (right, top, width, bottom),
        "status": (0, bottom, width, height),
    }


def metrics(delta, peak, box):
    x, y, right, bottom = box
    pixels = (right - x) * (bottom - y)
    if not pixels:
        return None
    histogram = peak.crop(box).histogram()
    return {
        "box": box,
        "mae": sum(ImageStat.Stat(delta.crop(box)).mean) / 3,
        "percent_gt_10": 100 * sum(histogram[11:]) / pixels,
        "percent_gt_30": 100 * sum(histogram[31:]) / pixels,
    }


def compare(root, out, scene):
    if not re.fullmatch(r"[\w.-]+", scene):
        raise ValueError("expected a capture ID without directory components")
    with Image.open(root / "reference" / f"{scene}.png") as image:
        reference = image.convert("RGB")
    with Image.open(root / "native" / f"{scene}.png") as image:
        native = image.convert("RGB")
    if reference.size != native.size:
        raise ValueError(f"size mismatch: reference {reference.size}, native {native.size}")

    width, height = reference.size
    delta = ImageChops.difference(reference, native)
    red, green, blue = delta.split()
    peak = ImageChops.lighter(ImageChops.lighter(red, green), blue)
    result = metrics(delta, peak, (0, 0, width, height))
    if scene.startswith("main-"):
        layout = root / "reference" / f"{scene}.json"
        zones = main_zones(layout, width, height)
        result["zones"] = {name: metrics(delta, peak, box) for name, box in zones.items()}

    pair = Image.new("RGB", (2 * width, height))
    pair.paste(reference)
    pair.paste(native, (width, 0))
    pair.save(out / f"{scene}-side-by-side.png")
    heat = ImageOps.colorize(peak, "black", "yellow", mid="red", midpoint=31)
    heat.save(out / f"{scene}-heatmap.png")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ids", nargs="*")
    parser.add_argument("--all", action="store_true", help="require every reference manifest state")
    parser.add_argument("--root", type=Path, default=ROOT,
                        help="directory containing reference/ and native/; writes diff/")
    args = parser.parse_args()
    out = args.root / "diff"
    out.mkdir(parents=True, exist_ok=True)
    report = {}
    failed = False
    ids = args.ids or ["main-http"]
    if args.all:
        if args.ids:
            parser.error("pass state IDs or --all")
        manifest = args.root / "reference" / "manifest.json"
        ids = [state["id"] for state in json.loads(manifest.read_text(encoding="utf-8"))["states"]]
        if not ids or len(ids) != len(set(ids)):
            parser.error("empty or duplicate reference state IDs")
    for scene in ids:
        try:
            result = compare(args.root, out, scene)
        except (OSError, ValueError, KeyError, TypeError) as error:
            failed = True
            report[scene] = {"error": str(error)}
            print(f"{scene}: {error}", file=sys.stderr)
            continue
        report[scene] = result
        for label, values in [(scene, result), *result.get("zones", {}).items()]:
            if values is None:
                print(f"{label}: absent")
                continue
            print(f"{label}: MAE {values['mae']:.6g}, "
                  f">10 {values['percent_gt_10']:.6g}%, >30 {values['percent_gt_30']:.6g}%")
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    scores = sorted((r["percent_gt_30"], key) for key, r in report.items() if "error" not in r)
    if scores:
        print(f"Compared {len(scores)}/{len(ids)} states; >30 median "
              f"{median(v for v, _ in scores):.3f}%, worst {scores[-1][0]:.3f}% ({scores[-1][1]})")
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
