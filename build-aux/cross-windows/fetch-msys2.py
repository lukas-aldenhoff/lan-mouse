#!/usr/bin/env python3
"""Download MSYS2 ucrt64 packages (with dependencies) and unpack them into a sysroot.

Usage: fetch-msys2.py <sysroot-dir> <package>...
"""
import io
import re
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

REPO = "https://mirror.msys2.org/mingw/ucrt64/"
PREFIX = "mingw-w64-ucrt-x86_64-"
# not needed at runtime for lan-mouse
SKIP = {"python", "tzdata"}


def load_db(cache: Path):
    db = cache / "ucrt64.db"
    if not db.exists():
        db.write_bytes(urllib.request.urlopen(REPO + "ucrt64.db").read())
    pkgs, provides = {}, {}
    data = db.read_bytes()
    if data[:4] == b"\x28\xb5\x2f\xfd":  # zstd magic
        data = subprocess.run(["zstd", "-dc"], input=data, check=True, capture_output=True).stdout
    with tarfile.open(fileobj=io.BytesIO(data)) as tf:
        for m in tf.getmembers():
            if not m.name.endswith("/desc"):
                continue
            f = tf.extractfile(m)
            assert f is not None
            text = f.read().decode()
            fields = dict(re.findall(r"%([A-Z]+)%\n(.*?)(?:\n\n|\Z)", text, re.S))
            name = fields["NAME"]
            deps = [re.split(r"[<>=]", d)[0] for d in fields.get("DEPENDS", "").split("\n") if d]
            pkgs[name] = (fields["FILENAME"], deps)
            for p in fields.get("PROVIDES", "").split("\n"):
                if p:
                    provides.setdefault(re.split(r"[<>=]", p)[0], name)
    return pkgs, provides


def main():
    sysroot = Path(sys.argv[1]).resolve()
    cache = sysroot.parent / (sysroot.name + "-cache")
    cache.mkdir(parents=True, exist_ok=True)
    sysroot.mkdir(parents=True, exist_ok=True)
    pkgs, provides = load_db(cache)

    todo = [PREFIX + p for p in sys.argv[2:]]
    seen = set()
    while todo:
        name = todo.pop()
        name = name if name in pkgs else provides.get(name, name)
        if name in seen or name.removeprefix(PREFIX) in SKIP:
            continue
        if name not in pkgs:
            print(f"warning: {name} not found, skipping", file=sys.stderr)
            continue
        seen.add(name)
        todo.extend(pkgs[name][1])

    for name in sorted(seen):
        filename = pkgs[name][0]
        archive = cache / filename
        if not archive.exists():
            print(f"downloading {filename}")
            archive.write_bytes(urllib.request.urlopen(REPO + filename).read())
        # .pkg.tar.zst: decompress with the zstd CLI, then untar (skipping pacman metadata)
        raw = subprocess.run(["zstd", "-dc", str(archive)], check=True, capture_output=True).stdout
        with tarfile.open(fileobj=io.BytesIO(raw)) as tf:
            members = [m for m in tf.getmembers() if m.name.startswith("ucrt64/")]
            tf.extractall(sysroot, members=members, filter="data")
    print(f"{len(seen)} packages in {sysroot / "ucrt64"}")


if __name__ == "__main__":
    main()
