#!/usr/bin/env python3
"""Packs a built launcher into dist/, the way the launcher itself expects to find it on a release.

    tools/package.py linux-x86_64    target/release/lily-launcher
    tools/package.py windows-x86_64  target/release/lily-launcher.exe
    tools/package.py macos-universal target/{x86_64,aarch64}-apple-darwin/release/lily-launcher

Needs nothing but Python and cargo, and on macOS the command line tools.
"""

import json
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PACKAGE = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]
NAME, VERSION = PACKAGE["name"], PACKAGE["version"]
LICENCE_NAME = re.compile("^(un)?licen[cs]e|^copying|^notice|OFL|UFL", re.IGNORECASE)
CODE = {".rs", ".py", ".pl", ".html", ".toml", ".json", ".ttf", ".otf"}


def run(*command, **options):
    return subprocess.run([str(c) for c in command], check=True, cwd=ROOT, **options)


def notices():
    """The licences of everything that is part of the program."""
    text = ["Lily Launcher contains the following works of others.\n"]
    for font in ("Fraunces", "Nunito"):
        text += ["=" * 80, f"The font {font}\n", (ROOT / f"assets/fonts/{font}-OFL.txt").read_text(encoding="utf-8")]

    tree = ("cargo", "tree", "--locked", "-e", "normal", "--target", "all", "--prefix", "none", "-f", "{p}")
    used = {tuple(line.split()[:2]) for line in run(*tree, capture_output=True, text=True).stdout.splitlines() if line}
    metadata = ("cargo", "metadata", "--locked", "--format-version", "1")
    packages = json.loads(run(*metadata, capture_output=True, encoding="utf-8").stdout)["packages"]
    crates = [p for p in packages if (p["name"], "v" + p["version"]) in used and p["name"] != NAME]
    assert len(crates) > 100, "the dependencies are missing"
    same = {}  # most crates share the very same text
    for p in crates:
        title = f"{p['name']} {p['version']} ({p['license'] or 'see below'}) {p['repository'] or ''}"
        # Also in folders: the fonts of egui have theirs there.
        files = (f for f in Path(p["manifest_path"]).parent.rglob("*") if f.is_file() and f.suffix not in CODE)
        files = sorted(f for f in files if LICENCE_NAME.search(f.name))
        licence = "\n\n".join(f.read_text(encoding="utf-8", errors="replace").strip() for f in files)
        if not licence:
            authors = ", ".join(re.sub(r" *<.*?>", "", a) for a in p["authors"]) or "its authors"
            licence = f"By {authors}. It comes without a text; those of the licences named here are elsewhere in this file."
        same.setdefault(licence, []).append(title)
    for licence, titles in same.items():
        text += ["=" * 80, *titles, "", licence, ""]
    return "\n".join(text)


def app(folder, binaries):
    """An application for macOS, for both kinds of processors, signed without an identity."""
    contents = folder / "Lily Launcher.app/Contents"
    (contents / "MacOS").mkdir(parents=True)
    (contents / "Resources").mkdir()
    program = contents / "MacOS" / NAME
    run("lipo", "-create", "-output", program, *binaries)
    program.chmod(0o755)
    shutil.copy(ROOT / "assets/icon.icns", contents / "Resources")
    info = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleDisplayName": "Lily Launcher",
        "CFBundleExecutable": NAME,
        "CFBundleIconFile": "icon",
        "CFBundleIdentifier": f"io.github.pnrxa.{NAME}",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "Lily Launcher",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": VERSION,
        "CFBundleVersion": VERSION,
        "LSApplicationCategoryType": "public.app-category.games",
        "LSMinimumSystemVersion": "11.0",
        "NSHighResolutionCapable": True,
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    (contents / "Resources/THIRD-PARTY.txt").write_text(notices(), encoding="utf-8")
    run("codesign", "--force", "--sign", "-", contents.parent)
    run("codesign", "--verify", "--strict", contents.parent)


def main(platform, *binaries):
    dist = ROOT / "dist"
    name = f"{NAME}-{VERSION}-{platform}"
    folder = dist / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    if platform.startswith("macos"):
        app(folder, [Path(b).resolve() for b in binaries])
    else:
        (binary,) = binaries
        shutil.copy(binary, folder)
        (folder / "THIRD-PARTY.txt").write_text(notices(), encoding="utf-8")

    files = sorted(f for f in folder.rglob("*") if f.is_file())
    if platform.startswith("linux"):
        archive = dist / f"{name}.tar.gz"
        shutil.copy(ROOT / "assets/icon.png", folder / f"{NAME}.png")
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(folder, name, filter=lambda e: e.replace(uid=0, gid=0, uname="", gname="", deep=False))
    else:
        archive = dist / f"{name}.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as out:
            for file in files:
                out.write(file, file.relative_to(folder if platform.startswith("macos") else dist))
    shutil.rmtree(folder)
    print(f"{archive.relative_to(ROOT)}: {archive.stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
