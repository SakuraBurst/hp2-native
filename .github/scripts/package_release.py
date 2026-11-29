"""Package the built player and its public notices, without any game data."""
import argparse
import os
from pathlib import Path
import tarfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
NOTICES = ("README.md", "LICENSE", "NOTICE", "THIRD-PARTY-LICENSES.txt")


def package(root, version, platform, target_dir=None):
    """Create a new release archive and reject mismatched versions or platforms."""
    expected = tomllib.loads((root / "apps/hp2-native/Cargo.toml").read_text())["package"]["version"]
    version = version.removeprefix("v")
    if version != expected:
        raise ValueError(f"tag version {version!r} differs from package {expected!r}")
    if platform not in ("linux-x86_64", "windows-x86_64"):
        raise ValueError(f"unsupported release platform {platform!r}")
    binary = "hp2-native.exe" if platform == "windows-x86_64" else "hp2-native"
    target_dir = root / "target" if target_dir is None else Path(target_dir)
    if not target_dir.is_absolute():
        target_dir = root / target_dir
    files = [(target_dir / "release" / binary, binary)]
    files.extend((root / name, name) for name in NOTICES)
    files.extend((root / name, name) for name in ("docs/BUILDING.md", "docs/DEVIATIONS.md"))
    files.extend((path, path.relative_to(root).as_posix())
                 for path in sorted((root / "docs/screenshots").glob("*.png")))
    for source, _ in files:
        if not source.is_file():
            raise ValueError(f"missing release input {source}")
    output = root / "dist"
    output.mkdir(exist_ok=True)
    suffix = ".zip" if platform == "windows-x86_64" else ".tar.gz"
    archive = output / f"hp2-native-{version}-{platform}{suffix}"
    if archive.exists():
        raise ValueError(f"archive already exists: {archive}")
    if suffix == ".zip":
        with zipfile.ZipFile(archive, "x", compression=zipfile.ZIP_DEFLATED) as stream:
            for source, name in files:
                stream.write(source, name)
    else:
        with tarfile.open(archive, "x:gz") as stream:
            for source, name in files:
                stream.add(source, arcname=name, recursive=False)
    return archive


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="tag, for example v0.1.0")
    parser.add_argument("--platform", required=True, choices=("linux-x86_64", "windows-x86_64"))
    args = parser.parse_args(argv)
    try:
        print(package(ROOT, args.version, args.platform, os.environ.get("CARGO_TARGET_DIR")))
    except (OSError, ValueError) as error:
        parser.exit(2, f"packaging: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
