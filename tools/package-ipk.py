#!/usr/bin/env python3
"""Package the TV build (tools/build-webos.sh) as an IPK in dist/.

The layout follows the IPKs the Homebrew Channel already installs (Luma's):
an ar archive of debian-binary, control.tar.gz and data.tar.gz, the app under
usr/palm/applications/<id>/ with SDL-webOS in lib/, and a packageinfo.json.

  tools/package-ipk.py                       dist/<id>_<version>_arm.ipk
  tools/package-ipk.py --repo URL            also dist/repo/: repo.json, the IPK
                                             and the icon, to be served at URL
  tools/package-ipk.py --release             also dist/release/: the IPK, its icon
                                             and <id>.manifest.json, to attach to
                                             the GitHub release v<version>, and
                                             the repo.json that points at them
  tools/package-ipk.py --repo-json MANIFEST  only print the repo.json for an app
                                             manifest that is already published

The app looks for its own updates where HOMECRAFT_FEED said when it was built: a
repo.json or a GitHub project. --release only takes a binary built with
HOMECRAFT_FEED=https://github.com/mbenitez343/homecraft.

The same binary always gives the same IPK: its files carry the date of the last
commit, or SOURCE_DATE_EPOCH. Needs Python 3.9 and Pillow (for the icon).
"""

import argparse
import gzip
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP_ID = "io.github.mbenitez343.homecraft"
PROJECT = "https://github.com/mbenitez343/homecraft"
DESCRIPTION = "Homebrew catalogue"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
BINARY = TARGET / "armv7-unknown-linux-gnueabi/release/homecraft"
SDL = ROOT / ".build/sdl-webos"
BACKGROUND = "#0c0e12"
ACCENT, DARK = (0x8F, 0xD6, 0xA8), (0x12, 0x15, 0x1B)


def version() -> str:
    text = (ROOT / "Cargo.toml").read_text()
    return re.search(r'^version = "([^"]+)"', text, re.M).group(1)


def source_date() -> int:
    """When the source is from, so that packaging twice gives the same bytes."""
    if epoch := os.environ.get("SOURCE_DATE_EPOCH"):
        return int(epoch)
    git = ["git", "-C", str(ROOT), "log", "-1", "--format=%ct"]
    out = subprocess.run(git, capture_output=True, text=True)
    return int(out.stdout) if out.returncode == 0 and out.stdout.strip() else 0


def is_arm_elf(data: bytes) -> bool:
    return data[:5] == b"\x7fELF\x01" and int.from_bytes(data[18:20], "little") == 40


def read_binary() -> bytes:
    """The TV build, checked: an old one would be shipped under a new version."""
    if not BINARY.exists() or not is_arm_elf(BINARY.read_bytes()):
        raise SystemExit(f"no TV build in {BINARY}: run tools/build-webos.sh first")
    sources = [ROOT / "Cargo.toml", ROOT / "Cargo.lock", *(ROOT / "crates").rglob("*.rs")]
    newer = [p for p in sources if p.stat().st_mtime > BINARY.stat().st_mtime]
    if newer:
        name = newer[0].relative_to(ROOT)
        raise SystemExit(f"{name} is newer than the TV build: run tools/build-webos.sh again")
    return BINARY.read_bytes()


def icon(size: int) -> bytes:
    """The sidebar logo: a green rounded square, a dark one inside, a green dot."""
    from PIL import Image, ImageDraw  # only the icon needs Pillow

    k = 4  # draw large, then scale down for smooth edges
    s = size * k
    im = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([0, 0, s - 1, s - 1], radius=s * 0.3, fill=ACCENT)
    a = s * 0.25
    d.rounded_rectangle([a, a, s - a, s - a], radius=s * 0.14, fill=DARK)
    b = s * 0.39
    d.rounded_rectangle([b, b, s - b, s - b], radius=s * 0.07, fill=ACCENT)
    out = io.BytesIO()
    im.resize((size, size), Image.LANCZOS).save(out, "PNG")
    return out.getvalue()


def splash() -> bytes:
    """What webOS shows while the app starts, instead of a grey screen: the logo
    and the name on the app's own background."""
    from PIL import Image, ImageDraw, ImageFont

    im = Image.new("RGB", (1920, 1080), BACKGROUND)
    size, gap = 176, 44
    font = ImageFont.truetype(str(ROOT / "assets/fonts/Inter-SemiBold.ttf"), 64)
    left, top, right, bottom = font.getbbox("Homecraft")
    y = (1080 - size - gap - (bottom - top)) // 2
    logo = Image.open(io.BytesIO(icon(size)))
    im.paste(logo, ((1920 - size) // 2, y), logo)
    at = ((1920 - (right - left)) // 2 - left, y + size + gap - top)
    ImageDraw.Draw(im).text(at, "Homecraft", font=font, fill="#f2f4f5")
    out = io.BytesIO()
    im.save(out, "PNG", optimize=True)
    return out.getvalue()


def tar_gz(files: dict[str, tuple[bytes, int]]) -> bytes:
    """files: path -> (bytes, mode). Directories are added as needed."""
    raw = io.BytesIO()
    now = source_date()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.GNU_FORMAT) as t:
        dirs = sorted({str(p) for f in files for p in Path(f).parents if str(p) != "."})
        for d in dirs:
            info = tarfile.TarInfo(f"./{d}/")
            info.type, info.mode, info.mtime = tarfile.DIRTYPE, 0o755, now
            t.addfile(info)
        for path, (data, mode) in sorted(files.items()):
            info = tarfile.TarInfo(f"./{path}")
            info.size, info.mode, info.mtime = len(data), mode, now
            t.addfile(info, io.BytesIO(data))
    return gzip.compress(raw.getvalue(), mtime=0)


def ar(members: list[tuple[str, bytes]]) -> bytes:
    out = bytearray(b"!<arch>\n")
    for name, data in members:
        header = f"{name:<16}{0:<12}{0:<6}{0:<6}{'100644':<8}{len(data):<10}`\n"
        out += header.encode() + data
        if len(data) % 2:
            out += b"\n"
    return bytes(out)


def manifest(v: str, sha: str, size: int, ipk_url: str, icon_url: str) -> dict:
    """The app manifest of the webosbrew format, as repos and releases carry it."""
    return {
        "id": APP_ID,
        "version": v,
        "type": "native",
        "title": "Homecraft",
        "appDescription": DESCRIPTION,
        "iconUri": icon_url,
        "sourceUrl": PROJECT,
        "rootRequired": True,
        "ipkUrl": ipk_url,
        "ipkHash": {"sha256": sha},
        "ipkSize": size,
    }


def write_release(ipk: Path, sha: str, v: str) -> Path:
    """The files of GitHub release v<version>: the IPK, the icon and the manifest."""
    out = ipk.parent / "release"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    shutil.copy(ipk, out / ipk.name)
    (out / "icon.png").write_bytes(icon(130))
    files = f"{PROJECT}/releases/download/v{v}"
    m = manifest(v, sha, ipk.stat().st_size, f"{files}/{ipk.name}", f"{files}/icon.png")
    path = out / f"{APP_ID}.manifest.json"
    path.write_text(json.dumps(m, indent=2, ensure_ascii=False) + "\n")
    (out / "repo.json").write_text(repo_json(m))
    return path


def write_repo(base: str, ipk: Path, sha: str, v: str) -> Path:
    """A one-app repository in the webosbrew format, next to its files."""
    base = base.rstrip("/")
    out = ipk.parent / "repo"
    out.mkdir(exist_ok=True)
    for old in out.glob("*.ipk"):
        old.unlink()
    shutil.copy(ipk, out / ipk.name)
    (out / "icon.png").write_bytes(icon(130))
    m = manifest(v, sha, ipk.stat().st_size, f"{base}/{ipk.name}", f"{base}/icon.png")
    path = out / "repo.json"
    path.write_text(repo_json(m))
    return path


def repo_json(m: dict) -> str:
    """A repository with this one app."""
    repo = {
        "paging": {"page": 1, "count": 1, "maxPage": 1, "itemsTotal": 1},
        "packages": [
            {
                "id": APP_ID,
                "title": "Homecraft",
                "iconUri": m["iconUri"],
                "shortDescription": DESCRIPTION,
                "manifest": m,
                "pool": "main",
            }
        ],
    }
    return json.dumps(repo, indent=2, ensure_ascii=False) + "\n"


def main() -> None:
    args = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    args.add_argument("--repo", metavar="URL", help="also write dist/repo/ for serving at URL")
    args.add_argument("--release", action="store_true", help="also write dist/release/ for GitHub")
    args.add_argument("--repo-json", metavar="MANIFEST", help="print the repo.json for MANIFEST")
    args = args.parse_args()
    if args.repo_json:
        print(repo_json(json.loads(Path(args.repo_json).read_text())), end="")
        return
    v = version()
    exe = read_binary()
    if args.release and PROJECT.encode() not in exe:
        raise SystemExit(f"this build does not look for updates in {PROJECT}: see --help")
    sdl = (SDL / "lib/libSDL2-2.0.so.0").read_bytes()
    if not is_arm_elf(sdl):
        raise SystemExit("bad SDL library: delete .build and run tools/setup-webos.sh")
    appinfo = {
        "id": APP_ID,
        "version": v,
        "vendor": "Homecraft",
        "type": "native",
        "main": "homecraft",
        "title": "Homecraft",
        "icon": "icon.png",
        "largeIcon": "icon-large.png",
        "appDescription": DESCRIPTION,
        "resolution": "1920x1080",
        # What Luma asks for to reach Luna and the Homebrew Channel's service.
        "requiredACG": ["application.launcher", "application.query", "lunabus.query"],
        "splashBackground": "splash.png",
        "iconColor": BACKGROUND,
        "bgColor": BACKGROUND,
    }
    app = f"usr/palm/applications/{APP_ID}"
    files = {
        f"{app}/homecraft": (exe, 0o755),
        f"{app}/appinfo.json": (json.dumps(appinfo, indent=2, ensure_ascii=False).encode(), 0o644),
        f"{app}/icon.png": (icon(80), 0o644),
        f"{app}/icon-large.png": (icon(130), 0o644),
        f"{app}/splash.png": (splash(), 0o644),
        f"{app}/lib/libSDL2-2.0.so.0": (sdl, 0o644),
        f"{app}/licenses/sdl2.txt": ((SDL / "share/licenses/SDL2/LICENSE.txt").read_bytes(), 0o644),
        **{
            f"{app}/licenses/{font.stem}.txt": (font.read_bytes(), 0o644)
            for font in sorted((ROOT / "assets/fonts").glob("*-OFL.txt"))
        },
        f"{app}/licenses/homecraft.txt": ((ROOT / "LICENSE").read_bytes(), 0o644),
        f"{app}/licenses/luma.txt": ((ROOT / "licenses/luma-MIT.txt").read_bytes(), 0o644),
        f"{app}/licenses/third-party.txt": (
            (ROOT / "licenses/THIRD-PARTY.txt").read_bytes(),
            0o644,
        ),
        f"usr/palm/packages/{APP_ID}/packageinfo.json": (
            json.dumps({"id": APP_ID, "version": v, "app": APP_ID}, indent=2).encode(),
            0o644,
        ),
    }
    size = sum(len(d) for d, _ in files.values())
    control = (
        f"Package: {APP_ID}\nVersion: {v}\nSection: misc\nPriority: optional\n"
        f"Architecture: arm\nInstalled-Size: {size}\nMaintainer: Homecraft\n"
        f"Description: {DESCRIPTION}\nwebOS-Package-Format-Version: 2\n"
        "webOS-Packager-Version: x.y.x\n"
    ).encode()
    ipk = ar(
        [
            ("debian-binary", b"2.0\n"),
            ("control.tar.gz", tar_gz({"control": (control, 0o644)})),
            ("data.tar.gz", tar_gz(files)),
        ]
    )
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    out = dist / f"{APP_ID}_{v}_arm.ipk"
    out.write_bytes(ipk)
    sha = hashlib.sha256(ipk).hexdigest()
    print(f"{out.relative_to(ROOT)}  {len(ipk) / 1e6:.1f} MB  sha256 {sha}")
    if args.repo:
        repo = write_repo(args.repo, out, sha, v)
        print(f"{repo.relative_to(ROOT)}  for {args.repo.rstrip('/')}/repo.json")
    if args.release:
        print(f"{write_release(out, sha, v).relative_to(ROOT)}  for {PROJECT}/releases/tag/v{v}")


if __name__ == "__main__":
    main()
