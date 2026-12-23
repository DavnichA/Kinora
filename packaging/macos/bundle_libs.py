#!/usr/bin/env python3
"""Copies libmpv, ffmpeg and every non-system library they need into an app bundle.

Usage: bundle_libs.py Kinora.app path/to/libmpv.2.dylib [path/to/ffmpeg]
Prints the oldest macOS version all bundled files support.
"""
import re
import shutil
import subprocess
import sys
from pathlib import Path

app, mpv = Path(sys.argv[1]), Path(sys.argv[2])
ffmpeg = Path(sys.argv[3]) if len(sys.argv) > 3 else None
frameworks, macos = app / "Contents/Frameworks", app / "Contents/MacOS"
frameworks.mkdir(parents=True, exist_ok=True)


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


def deps(path):
    lines = run("otool", "-L", str(path)).splitlines()[1:]
    return [line.strip().split(" (")[0] for line in lines]


def rpaths(path):
    return re.findall(r"cmd LC_RPATH\n.*?\n\s+path (.*?) \(offset", run("otool", "-l", str(path)))


def resolve(ref, origin):
    """Real file behind a load command, or None for system libraries."""
    if ref.startswith(("/usr/lib/", "/System/")):
        return None
    if ref.startswith("@"):
        name = ref.split("/", 1)[1]
        roots = [origin.parent] + [
            Path(r.replace("@loader_path", str(origin.parent)).replace("@executable_path", str(origin.parent)))
            for r in rpaths(origin)
        ] + [Path("/opt/homebrew/lib"), Path("/usr/local/lib")]
        for r in roots:
            if (r / name).exists():
                return (r / name).resolve()
        raise SystemExit(f"cannot find {ref} needed by {origin}")
    return Path(ref).resolve()


copied = {}  # real source file -> name in Frameworks


def install(source, target, prefix):
    shutil.copy(source, target)
    target.chmod(0o755)
    changes = []
    for ref in deps(source):
        real = resolve(ref, source)
        if real is None or real == source:
            continue
        name = Path(ref).name
        if real not in copied:
            copied[real] = name
            install(real, frameworks / name, "@loader_path")
        changes += ["-change", ref, f"{prefix}/{copied[real]}"]
    if target.suffix == ".dylib":
        changes += ["-id", f"@rpath/{target.name}"]
    if changes:
        subprocess.run(["install_name_tool", *changes, str(target)], check=True, stderr=subprocess.DEVNULL)
    subprocess.run(["codesign", "--force", "--sign", "-", str(target)], check=True, stderr=subprocess.DEVNULL)


real = mpv.resolve()
copied[real] = "libmpv.2.dylib"
install(real, frameworks / "libmpv.2.dylib", "@loader_path")
if ffmpeg:
    install(ffmpeg.resolve(), macos / "ffmpeg", "@executable_path/../Frameworks")

oldest = (11, 0)
for f in [*frameworks.iterdir(), *([macos / "ffmpeg"] if ffmpeg else [])]:
    left = [d for d in deps(f) if d.startswith(("/opt/", "/usr/local/"))]
    if left:
        raise SystemExit(f"{f.name} still refers to {left}")
    for v in re.findall(r"minos (\d+)\.(\d+)", run("otool", "-l", str(f))):
        oldest = max(oldest, (int(v[0]), int(v[1])))
print(f"{oldest[0]}.{oldest[1]}")
