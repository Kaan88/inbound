#!/usr/bin/env python3
"""Generate RUST-DESKTOP-NOTICES.md after the locked Unix desktop build."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import xml.etree.ElementTree as ET

SCRIPTS = Path(__file__).resolve().parent
DESKTOP = SCRIPTS.parent / "src/DownloadManager.Desktop.Rust"
REVISION = "32a974466330d69c79064b4c8ebde711559ae273"
TOOLKIT = f"git+https://github.com/Kaan88/markdown-shared-rs.git?rev={REVISION}#{REVISION}"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE = re.compile(r"^(LICEN[CS]E|COPYING|UNLICENSE|NOTICES?|COPYRIGHT|AUTHORS)([-._]|$)", re.I)

# These archives omit the workspace license. Choose MIT, preserving the
# original attribution from madsmtm/objc2@4fc083f1/LICENSE.txt. Newer
# releases refer to the standard MIT terms in LICENSE.md. rust-dispatch
# declares MIT and names Steven Sheldon as its author in Cargo.toml.
MIT_PACKAGES = {
    "block2 v0.5.1", "block2 v0.6.2", "dispatch v0.2.0", "dispatch2 v0.3.1",
    "objc-sys v0.3.5", "objc2 v0.5.3", "objc2 v0.6.5", "objc2-encode v4.1.0",
    "objc2-app-kit v0.2.2", "objc2-app-kit v0.3.2",
    "objc2-foundation v0.2.2", "objc2-foundation v0.3.2",
    "objc2-core-foundation v0.3.2", "objc2-core-graphics v0.3.2",
    "objc2-core-services v0.3.2", "objc2-core-text v0.3.2", "objc2-quartz-core v0.3.2",
}
MIT = """MIT License

Copyright (c) Steven Sheldon

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def cargo(*args):
    return subprocess.check_output(
        ["cargo", *args, "--locked", "--offline", "--color", "never"], cwd=DESKTOP
    ).decode("utf-8")


def dependencies(target):
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
    packages = {}
    for package in metadata["packages"]:
        key = f"{package['name']} v{package['version']}"
        if key in packages:
            raise ValueError(f"Ambiguous Cargo sources for {key}")
        packages[key] = package

    # Metadata includes dev-only features. Use Cargo's target-specific normal
    # edges, ignoring repeated paths and retaining every distinct version.
    tree = cargo("tree", "--target", target, "--edges", "normal", "--prefix", "none", "--format", "{p}")
    selected = {}
    for line in tree.splitlines():
        key = " ".join(line.split()[:2])
        if key not in packages:
            raise ValueError(f"Unexpected cargo tree entry: {line}")
        if packages[key]["id"] != metadata["resolve"]["root"]:
            selected[key] = packages[key]
    if not selected:
        raise ValueError("Empty Rust dependency tree")
    return selected


def read(path):
    text = path.read_text(encoding="utf-8-sig").rstrip()
    if not text:
        raise ValueError(f"Empty notice: {path}")
    return text


def directory(package):
    return Path(package["manifest_path"]).parent


def notices(key, package, packages):
    root = directory(package)
    if key == "accesskit v0.25.2":
        # The crate omits its workspace license files. Use the Apache option.
        header = read(root / "src/lib.rs")
        apache = read(directory(packages["winit v0.30.13"]) / "LICENSE")
        chromium = read(SCRIPTS / "rust-desktop-notices.chromium.txt")
        if (not header.startswith("// Copyright ") or "LICENSE-APACHE" not in header
                or chromium.splitlines()[0] not in header or "END OF TERMS AND CONDITIONS" not in apache):
            raise ValueError(f"Review Apache and Chromium notices for {key}")
        return {"Apache-2.0": apache, "Copyright": header.splitlines()[0][3:], "Chromium BSD": chromium}

    files = {p.name: read(p) for p in sorted(root.iterdir(), key=lambda p: p.name)
             if p.is_file() and NOTICE.match(p.name)}
    if key in MIT_PACKAGES and "MIT" in package["license"].split(" OR "):
        files["MIT"] = MIT
        files["Attribution"] = package["repository"] + "\nAuthors: " + (
            ", ".join(package["authors"]) or "The objc2 project contributors"
        )
    elif not any(name.upper().startswith(("LICEN", "COPYING", "UNLICENSE")) for name in files):
        raise ValueError(f"No license text for {key}")

    if package["name"] == "tracing-core":
        files["src/spin/LICENSE"] = read(root / "src/spin/LICENSE")
    if package["name"] in ("wayland-client", "wayland-protocols", "wayland-protocols-plasma",
                            "wayland-protocols-wlr"):
        # Generated bindings derive from protocol definitions with individual credits.
        for path in sorted(root.rglob("*"), key=lambda p: p.relative_to(root).as_posix()):
            name = path.relative_to(root).as_posix()
            if path.name in ("COPYING", "COPYING.LIB"):
                files[name] = read(path)
            elif path.suffix == ".xml":
                copyright_text = ET.parse(path).findtext("copyright")
                if copyright_text:
                    files[name] = copyright_text.strip()
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    packages = dependencies(args.target)
    lines = ["# Inbound Rust desktop dependency notices", "",
             f"Unix production dependencies ({args.target}). Numbers refer to the texts below.", ""]
    texts = {}
    for key, package in sorted(packages.items()):
        if (package["source"] == TOOLKIT and package["name"] in ("mdshared-app", "mdshared-text", "mdshared-ui")
                and not package["license"] and not package["license_file"]):
            lines.append(f"- {key} : owner-supplied markdown-shared-rs ({REVISION}); no license declared.")
            continue
        if package["source"] != REGISTRY or not package["license"] or package["license_file"]:
            raise ValueError(f"Review license/source for {key}")
        refs = []
        for name, text in notices(key, package, packages).items():
            number = texts.setdefault(text, len(texts) + 1)
            refs.append(f"{name} ({number})")
        lines.append(f"- {key} : {package['license']}; {', '.join(refs)}")
    for text, number in texts.items():
        lines.extend(["", f"## Text {number}", "", "~~~~", text, "~~~~"])
    args.output.mkdir(parents=True, exist_ok=True)
    path = args.output / "RUST-DESKTOP-NOTICES.md"
    path.write_bytes(("\n".join(lines) + "\n").encode("utf-8"))
    print(f"Wrote {path} ({len(packages)} dependencies, {len(texts)} distinct texts).")


if __name__ == "__main__":
    main()
