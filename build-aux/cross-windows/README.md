# Cross-compiling for Windows from Linux / WSL

Builds `lan-mouse.exe` with the GTK frontend and bundles every DLL and the
GTK runtime data it needs, ready to copy to a Windows machine.

## Prerequisites (Debian/Ubuntu)

```sh
sudo apt install gcc-mingw-w64-x86-64 libglib2.0-dev libglib2.0-dev-bin pkg-config zstd
rustup target add x86_64-pc-windows-gnu
```

## Build

```sh
build-aux/cross-windows/build-windows.sh
```

The first run downloads MSYS2's prebuilt `ucrt64` GTK4/libadwaita packages
(~600 MB) into `target/msys2-sysroot`. The bundle lands in
`target/windows-dist/`; copy the whole folder to Windows and run
`lan-mouse.exe`.

## Notes

- `libwinpthread-1.dll` must be bundled: otherwise Windows may pick up an
  incompatible copy from another program on `PATH` (error `0xc000007b`).
- `glib-2.0` schemas are compiled on the build host; the format is
  platform independent.
