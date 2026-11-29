"""Collect licenses for normal Linux and Windows player dependencies.

The default is offline. Release CI may explicitly request online metadata.
Proc-macro, build-only and dev-only dependency subgraphs are not shipped code.
Identical complete license texts are printed once and referenced by each crate.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
TARGETS = (
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "x86_64-pc-windows-gnu",
)


def normal_packages(metadata, binary="hp2-native"):
    """Return the normal non-proc-macro graph reachable from the player."""
    packages = {p["id"]: p for p in metadata["packages"]}
    roots = [p["id"] for p in packages.values() if p["name"] == binary]
    if len(roots) != 1:
        raise ValueError(f"expected one {binary} package, found {len(roots)}")
    resolve = metadata.get("resolve")
    if not isinstance(resolve, dict):
        raise ValueError("Cargo metadata has no resolved dependency graph")
    nodes = {n["id"]: n for n in resolve["nodes"]}
    pending, seen, result = roots[:], set(), {}
    while pending:
        identity = pending.pop()
        if identity in seen:
            continue
        seen.add(identity)
        package = packages[identity]
        if any("proc-macro" in t["kind"] for t in package["targets"]):
            continue
        if package.get("source") is not None:
            result[identity] = package
        for dep in nodes[identity]["deps"]:
            kinds = dep.get("dep_kinds")
            if not isinstance(kinds, list) or not kinds:
                raise ValueError(f"missing dependency kinds for {dep['pkg']}")
            if any(kind.get("kind") is None for kind in kinds):
                pending.append(dep["pkg"])
    return result


def metadata_for(target, offline):
    args = ["cargo", "metadata", "--format-version", "1", "--locked",
            "--filter-platform", target]
    if offline:
        args.append("--offline")
    completed = subprocess.run(args, cwd=ROOT, check=True, capture_output=True,
                               text=True)
    return json.loads(completed.stdout)


def license_files(package):
    """Find the crate's distributed license/copyright notices, with no path leak."""
    root = Path(package["manifest_path"]).parent
    if not root.is_dir():
        return []
    files = set()
    for path in root.iterdir():
        upper = path.name.upper()
        if path.is_file() and upper.startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
            files.add(path)
        elif path.is_dir() and upper in ("LICENSE", "LICENSES", "LICENCES"):
            files.update(p for p in path.rglob("*") if p.is_file())
    declared = package.get("license_file")
    if declared and (root / declared).is_file():
        files.add(root / declared)
    return [(path.relative_to(root).as_posix(), path.read_text(encoding="utf-8-sig"))
            for path in sorted(files)]


def render(packages):
    """Return readable notices; shared text references preserve full attribution."""
    rows = ["hp2-native — third-party Rust licenses", "",
            "Normal dependency graphs for Linux x86-64 and Windows x86-64 (MSVC/GNU).",
            "Build-only tools, development dependencies and proc-macro tools are excluded.",
            "Workspace code is covered by the project's LICENSE and NOTICE.",
            "Identical complete texts are shared below; each crate names its text entries.", ""]
    texts, text_numbers = [], {}
    expressions = set()
    ordered = sorted(packages.values(), key=lambda p: (p["name"], p["version"]))
    for package in ordered:
        expression = package.get("license") or "UNSPECIFIED (see crate)"
        expressions.add(expression)
        rows.extend([f"{package['name']} {package['version']}", f"SPDX: {expression}",
                     f"Source: https://crates.io/crates/{package['name']}/{package['version']}"])
        files = license_files(package)
        if not files and Path(package["manifest_path"]).is_file() and expression in (
            "Apache-2.0", "MIT OR Apache-2.0", "Apache-2.0 OR MIT"
        ):
            # Some published crates declare Apache but omit license files entirely.
            # Supply its canonical terms rather than implying an online fetch fixes that.
            rows.append("Upstream crate contains no license file; declared Apache-2.0 option:")
            files = [("Apache-2.0 canonical terms", (ROOT / "LICENSE").read_text(encoding="utf-8"))]
        if not files:
            rows.append("text: see crate (local license text unavailable)")
        for filename, content in files:
            if content not in text_numbers:
                text_numbers[content] = len(texts) + 1
                texts.append(content)
            rows.append(f"{filename}: shared text {text_numbers[content]}")
        rows.append("")
    for number, content in enumerate(texts, 1):
        rows.extend([f"===== SHARED TEXT {number} =====", content.rstrip(), ""])
    return "\n".join(rows) + "\n", len(ordered), sorted(expressions)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--online", action="store_true", help="allow Cargo fetches (release CI)")
    parser.add_argument("--output", type=Path, default=ROOT / "THIRD-PARTY-LICENSES.txt")
    args = parser.parse_args(argv)
    try:
        packages = {}
        for target in TARGETS:
            packages.update(normal_packages(metadata_for(target, not args.online)))
        text, count, expressions = render(packages)
        args.output.write_text(text, encoding="utf-8")
        print(f"{count} crates; {len(text.encode('utf-8'))} bytes")
        print("SPDX: " + "; ".join(expressions))
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        if isinstance(error, subprocess.CalledProcessError):
            print(error.stderr, file=sys.stderr)
        else:
            print(f"third-party licenses: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
