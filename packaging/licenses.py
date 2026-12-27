# Copyright the Shelf contributors
# SPDX-License-Identifier: MIT
"""Prints the licenses of everything the program contains, as they require."""
import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8")


def cargo(*arguments):
    command = ["cargo", *arguments, "--locked"]
    return subprocess.run(command, capture_output=True, check=True, encoding="utf-8").stdout


tree = cargo("tree", "-p", "shelf", "-e", "normal", "--prefix", "none", "-f", "{p}")
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
packages = json.loads(cargo("metadata", "--format-version", "1"))["packages"]

packages_by_text = defaultdict(list)
for package in packages:
    if (package["name"], "v" + package["version"]) not in used:
        continue

    folder = Path(package["manifest_path"]).parent
    # Packages from git often have their license only in the folder of the repository.
    folders = [folder, *list(folder.parents)[:2]] if "git+" in package["id"] else [folder]
    found = (sorted(it.glob("LICEN[SC]E*")) + sorted(it.glob("COPYING*")) for it in folders)
    files = [file for file in next(filter(None, found), []) if file.is_file()]

    name = f"{package['name']} {package['version']} {package['license']}"
    texts = [file.read_text("utf-8", "replace").strip() for file in files]
    for text in texts or [f"See {package['repository']}"]:
        packages_by_text[text].append(name)

for file in sorted(Path("crates/shelf/assets").rglob("*.txt")):
    packages_by_text[file.read_text("utf-8").strip()].append(f"{file.parent.name}/{file.stem}")

for text, names in packages_by_text.items():
    print("=" * 80, *names, "", text, "", sep="\n")
