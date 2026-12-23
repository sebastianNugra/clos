#!/usr/bin/env python3
"""Collects the licenses of every library that ends up in the ISO.

    collect-licenses.py <cargo> <output file>

It fails if a library has a license that nobody has looked at yet.
"""

import json
import pathlib
import subprocess
import sys

ACCEPTED = {"0BSD", "Apache-2.0", "BSD-3-Clause", "CDLA-Permissive-2.0", "ISC", "MIT", "Zlib"}
TARGET = "x86_64-unknown-none"


def is_accepted(expression):
    """Whether one of the alternatives consists of accepted licenses."""
    alternatives = expression.replace("/", " OR ").replace("(", "").replace(")", "")
    return any(
        all(part.strip() in ACCEPTED for part in alternative.split(" AND "))
        for alternative in alternatives.split(" OR ")
    )


def main():
    cargo, output = sys.argv[1], pathlib.Path(sys.argv[2])
    tree = subprocess.run(
        [cargo, "tree", "--locked", "--target", TARGET, "--prefix", "none"]
        # Procedural macros run while compiling and leave nothing of themselves.
        + ["--edges", "normal,no-proc-macro", "--package", "clos-kernel", "--package", "clos-programs", "--format", "{p}"],
        check=True, capture_output=True, text=True,
    ).stdout  # fmt: skip
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    metadata = json.loads(
        subprocess.run(
            [cargo, "metadata", "--locked", "--format-version", "1"],
            check=True, capture_output=True, text=True,
        ).stdout  # fmt: skip
    )
    parts = ["Libraries in CLOS and their licenses\n"]
    problems = []
    count = 0
    for package in sorted(metadata["packages"], key=lambda package: package["name"]):
        name, version = package["name"], package["version"]
        if (name, f"v{version}") not in used or package["source"] is None:
            continue
        count += 1
        license_name = package["license"] or "unknown"
        if not is_accepted(license_name):
            problems.append(f"{name} {version}: {license_name}")
        folder = pathlib.Path(package["manifest_path"]).parent
        files = sorted(
            file for file in folder.iterdir()
            if file.is_file() and file.name.upper().startswith(("LICENSE", "COPYING", "NOTICE"))
        )  # fmt: skip
        authors = ", ".join(author.split(" <")[0] for author in package["authors"])
        parts.append(f"{'=' * 78}\n{name} {version}\nLicense: {license_name}\nAuthors: {authors}\n")
        for file in files:
            text = file.read_text("utf-8", errors="replace").strip()
            parts.append(f"--- {file.name}\n\n{text}\n")
    if problems:
        sys.exit("Licenses to look at first:\n" + "\n".join(problems))
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(parts), "utf-8")
    print(f"Collected the licenses of {count} libraries")


main()
