#!/usr/bin/env python3
"""Turn a shot's rendered frames into one file the site streams: site/film/<set>-<shot>.film

    python3 site/render/pack.py FRAMES_DIR            # FRAMES_DIR/<wide|tall>/<shot>/0000.webp ...
    python3 site/render/pack.py FRAMES_DIR wide 1 2   # only these

A .film file: "WF1\\0", how many frames the shot has and how many are in the file (u16 each, big
endian), then for each frame its number (u16) and size (u32), then the WebP files in that order.
The order is coarse to fine (every 8th frame, then the ones between), so the page can show the
whole shot roughly after the first eighth of the download. Next to it goes one still per shot,
<set>-<shot>.webp, for slow connections and for people who asked for less motion.
Needs ffmpeg with libwebp.
"""
import concurrent.futures
import pathlib
import struct
import subprocess
import sys
import tempfile

OUT = pathlib.Path(__file__).resolve().parent.parent / "film"
SHOTS = ["idle", "1", "2", "3", "4", "5", "6"]
# Width, WebP quality, and which frames to keep (phones get every second one and a slower connection).
SETS = {"wide": (1600, 64, 1), "tall": (810, 58, 2)}
STILL = {"idle": 0, "1": 60, "2": 8, "3": 36, "4": 70, "5": 30, "6": 80}
GIFT = 71  # the frame of shot 5 behind the page a share link opens: the closed parcel, on its own


def shrink(src, dst, width, quality):
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(src), "-vf", f"scale={width}:-2:flags=lanczos",
                    "-c:v", "libwebp", "-quality", str(quality), "-compression_level", "2", str(dst)], check=True)
    return dst.read_bytes()


def order(count):
    seen = []
    for step in (8, 4, 2, 1):
        seen += [i for i in range(0, count, step) if i not in seen]
    return seen


def pack(frames, name, shot):
    width, quality, every = SETS[name]
    files = sorted((frames / name / shot).glob("*.webp"))
    numbers = [int(f.stem) for f in files]
    if not files or numbers != list(range(len(files))):
        print(f"{name}-{shot}: skipped, frames missing ({len(files)} here)")
        return
    keep = files[::every]
    with tempfile.TemporaryDirectory() as tmp, concurrent.futures.ThreadPoolExecutor(6) as pool:
        data = list(pool.map(lambda f: shrink(f, pathlib.Path(tmp) / f.name, width, quality), keep))
        shrink(files[min(STILL[shot], len(files) - 1)], OUT / f"{name}-{shot}.webp", width, quality)
        if shot == "5":
            shrink(files[min(GIFT, len(files) - 1)], OUT / f"{name}-gift.webp", width, quality)
    parts = [(i, data[i]) for i in order(len(keep))]
    head = b"WF1\0" + struct.pack(">HH", len(keep), len(parts)) + b"".join(struct.pack(">HI", i, len(d)) for i, d in parts)
    (OUT / f"{name}-{shot}.film").write_bytes(head + b"".join(d for _, d in parts))
    print(f"{name}-{shot}: {len(keep)} frames, {(len(head) + sum(map(len, data))) / 1e6:.2f} MB")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    OUT.mkdir(exist_ok=True)
    root = pathlib.Path(sys.argv[1])
    sets = [sys.argv[2]] if len(sys.argv) > 2 else [s for s in SETS if (root / s).is_dir()]
    for name in sets:
        for shot in sys.argv[3:] or [s for s in SHOTS if (root / name / s).is_dir()]:
            pack(root, name, shot)
