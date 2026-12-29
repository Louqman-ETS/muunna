"""Compare the slides that Muunna draws with those of LibreOffice, picture by picture (Linux).

    python3 packaging/slides.py <muunna> <pptx or folder>... [--keep <folder>]

A score of 1 means the same picture; it is the mean SSIM of the three colours at 640 pixels wide.
Needs soffice, pdftoppm, numpy and Pillow. Sets that are free to share: `samples/slides.pptx`, and the test files of
Apache POI (test-data/slideshow, Apache 2.0), LibreOffice (sd/qa/unit/data/pptx, MPL 2.0) and python-pptx (MIT).
"""

import argparse
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image


def mean(a, k=8):
    """Mean of each square of k pixels."""
    for axis in (0, 1):
        c = np.cumsum(np.insert(a, 0, 0, axis), axis)
        a = (np.take(c, range(k, c.shape[axis]), axis) - np.take(c, range(c.shape[axis] - k), axis)) / k
    return a


def alike(a, b):
    ma, mb = mean(a), mean(b)
    va, vb, both = mean(a * a) - ma * ma, mean(b * b) - mb * mb, mean(a * b) - ma * mb
    return (((2 * ma * mb + 6.5) * (2 * both + 58.5)) / ((ma * ma + mb * mb + 6.5) * (va + vb + 58.5))).mean()


def score(first, second):
    a = Image.open(first).convert("RGB")
    b = Image.open(second).convert("RGB").resize(a.size)
    a, b = np.asarray(a, float), np.asarray(b, float)
    return float(np.mean([alike(a[..., i], b[..., i]) for i in range(3)]))


def pictures(pdf, folder):
    folder.mkdir()
    subprocess.run(["pdftoppm", "-scale-to-x", "640", "-scale-to-y", "-1", "-png", pdf, folder / "p"], capture_output=True, timeout=300)
    return sorted(folder.iterdir())


def compare(muunna, deck, folder):
    folder.mkdir(parents=True)
    copy = folder / "deck.pptx"
    shutil.copy(deck, copy)
    office = ["soffice", f"-env:UserInstallation={(folder / 'profile').as_uri()}", "--headless", "--convert-to", "pdf", "--outdir", folder / "office", copy]
    subprocess.run(office, capture_output=True, timeout=300)
    shutil.rmtree(folder / "profile", ignore_errors=True)
    if not (folder / "office/deck.pdf").exists():
        return deck, None, "LibreOffice cannot read it"
    # Without a path to LibreOffice nor one beside it, Muunna draws the slides itself.
    made = subprocess.run([muunna, copy, "--to", "pdf", "-o", folder / "muunna.pdf"], env={"PATH": "/none"}, capture_output=True, text=True, timeout=300)
    if made.returncode:
        return deck, None, "Muunna: " + made.stderr.strip()
    want, got = pictures(folder / "office/deck.pdf", folder / "want"), pictures(folder / "muunna.pdf", folder / "got")
    return deck, [score(a, b) for a, b in zip(want, got)], "" if len(want) == len(got) else f"{len(got)} pages in place of {len(want)}"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("muunna", type=Path)
    p.add_argument("decks", type=Path, nargs="+")
    p.add_argument("--keep", type=Path, help="new folder for the pictures")
    a = p.parse_args()
    decks = [f for d in a.decks for f in (sorted(d.rglob("*.pptx")) if d.is_dir() else [d])]
    root = a.keep or Path(tempfile.mkdtemp())
    root.mkdir(parents=True, exist_ok=True)
    alone = root.resolve() / "alone"
    alone.mkdir()
    muunna = shutil.copy(a.muunna.resolve(), alone)
    with ThreadPoolExecutor() as pool:
        done = list(pool.map(lambda i: compare(muunna, decks[i], root.resolve() / str(i)), range(len(decks))))
    if not a.keep:
        shutil.rmtree(root)
    for deck, scores, note in done:
        print(f"{np.mean(scores):.3f}" if scores else "  -  ", deck, note)
    every = [s for _, scores, _ in done for s in scores or []]
    if not every:
        sys.exit("Nothing to compare.")
    print(f"{len(every)} slides: mean {np.mean(every):.3f}, median {np.median(every):.3f}, worst tenth under {np.quantile(every, 0.1):.3f}")


main()
