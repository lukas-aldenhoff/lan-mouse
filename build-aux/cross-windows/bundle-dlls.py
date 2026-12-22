#!/usr/bin/env python3
"""Copy the DLLs a Windows executable needs (transitively) from a DLL directory.

Usage: bundle-dlls.py <exe> <dll-dir> <out-dir>
Imports are read with `x86_64-w64-mingw32-objdump -p`; system DLLs not found in
<dll-dir> are assumed to come with Windows.
"""
import shutil
import subprocess
import sys
from pathlib import Path


def imports(path: Path) -> list[str]:
    out = subprocess.run(
        ["x86_64-w64-mingw32-objdump", "-p", str(path)], check=True, capture_output=True, text=True
    ).stdout
    return [line.split("DLL Name:")[1].strip() for line in out.splitlines() if "DLL Name:" in line]


def main():
    exe, dll_dir, out = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    available = {p.name.lower(): p for p in dll_dir.glob("*.dll")}
    todo, done = [exe], set()
    while todo:
        for name in imports(todo.pop()):
            key = name.lower()
            if key in done or key not in available:
                continue
            done.add(key)
            shutil.copy2(available[key], out / available[key].name)
            todo.append(available[key])
    print(f"bundled {len(done)} DLLs")


if __name__ == "__main__":
    main()
