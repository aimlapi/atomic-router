#!/usr/bin/env python3
"""Validate ADR cross-reference integrity across the atomic-router corpus.

Definitions live only in the cluster files `docs/decisions/*.md`
(`### D<n>. Title...`). References are checked across the markdown/text corpus:
`docs/**`, `spec/**`, `skills/**`, `.agents/**`, `.github/**`, plus `AGENTS.md`,
`CLAUDE.md`, `README.md`, `CONTRIBUTING.md` and `llms.txt`.

Checks:
  1. Every ADR ID definition (`### D<n>. ...`) is unique across the corpus.
  2. Every ADR ID reference resolves to a definition. The documented holes
     D163 and D164 (referenced in D239 and spec/implementation-plan.md but never
     defined) are allowed; any other unresolved ID is an error.
  3. ADRs defined but never referenced elsewhere are reported as warnings.
  4. `superseded by D<n>` markers name an ADR that exists (and not itself on
     its own definition heading).

Usage:
    scripts/check-adr-refs.py [--quiet]

Exits non-zero if any error was found. `--quiet` prints errors only (no
summary, no warnings). Python 3 standard library only.
"""

import argparse
import re
import sys
from pathlib import Path

# A heading that *defines* an ADR: "### D52. Title..."
DEF_RE = re.compile(r"^###\s+(D\d+)\.")
# Any ADR-shaped token, anywhere. The lookarounds keep ID3, hex tokens such as
# 7DCD249CEBF0FF6C and 4AA35F3D8B22D725, and identifiers like D2X out.
REF_RE = re.compile(r"(?<![0-9A-Za-z_])D\d+(?![0-9A-Za-z_])")
# "superseded by D52" (case-insensitive; prose-tolerant).
SUPERSEDED_RE = re.compile(r"superseded\s+by\s+(D\d+)", re.IGNORECASE)
# Known, documented ID holes: referenced but never defined.
KNOWN_HOLES = {"D163", "D164"}

REPO_ROOT = Path(__file__).resolve().parent.parent


def collect_files():
    """Return the markdown/text files to scan, in a deterministic order."""
    files = []

    docs = REPO_ROOT / "docs"
    if docs.is_dir():
        files.extend(sorted(path for path in docs.rglob("*.md") if path.is_file()))

    for dirname in ("spec", "skills", ".agents", ".github"):
        directory = REPO_ROOT / dirname
        if directory.is_dir():
            files.extend(sorted(path for path in directory.rglob("*.md") if path.is_file()))

    for name in ("AGENTS.md", "CLAUDE.md", "README.md", "CONTRIBUTING.md", "llms.txt"):
        path = REPO_ROOT / name
        if path.is_file():
            files.append(path)

    seen = set()
    unique = []
    for path in files:
        key = path.resolve()
        if key not in seen:
            seen.add(key)
            unique.append(path)
    return unique


def describe_layout():
    """Report which decisions layout is on disk (informational only)."""
    split_dir = REPO_ROOT / "docs" / "decisions"
    single = REPO_ROOT / "docs" / "decisions.md"
    if split_dir.is_dir():
        return "split (docs/decisions/*.md + docs/decisions.md index)"
    if single.is_file():
        return "single-file (docs/decisions.md)"
    return "unknown (no decisions.md and no docs/decisions/)"


def rel(path):
    return str(path.relative_to(REPO_ROOT))


def scan(files):
    """Return (definitions, references, supersessions).

    definitions:   adr_id -> list of (file, lineno)
    references:    list of (adr_id, file, lineno, line_text, is_own_definition)
    supersessions: list of (old_id_or_None, new_id, file, lineno)
    """
    definitions = {}
    references = []
    supersessions = []

    for path in files:
        text = path.read_text(encoding="utf-8")
        for lineno, line in enumerate(text.splitlines(), start=1):
            def_match = DEF_RE.match(line)
            defined_here = def_match.group(1) if def_match else None

            if defined_here:
                definitions.setdefault(defined_here, []).append((path, lineno))

            for sup in SUPERSEDED_RE.finditer(line):
                supersessions.append((defined_here, sup.group(1), path, lineno))

            for ref in REF_RE.finditer(line):
                adr_id = ref.group(0)
                is_own = defined_here == adr_id
                references.append((adr_id, path, lineno, line.strip(), is_own))

    return definitions, references, supersessions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--quiet", action="store_true", help="print errors only (no summary, no warnings)"
    )
    args = parser.parse_args()

    files = collect_files()
    if not files:
        print("error: no markdown files found under", REPO_ROOT, file=sys.stderr)
        return 1

    definitions, references, supersessions = scan(files)

    errors = []
    warnings = []

    # 1. Duplicate definitions.
    for adr_id, sites in sorted(definitions.items()):
        if len(sites) > 1:
            where = ", ".join(f"{rel(p)}:{n}" for p, n in sites)
            errors.append(f"duplicate definition of {adr_id}: {where}")

    # 2. Unresolved references (documented holes are allowed exactly).
    for adr_id, path, lineno, line, _is_own in references:
        if adr_id not in definitions and adr_id not in KNOWN_HOLES:
            errors.append(f"{rel(path)}:{lineno}: unresolved reference {adr_id}\n    {line}")

    # 3. Defined but never referenced elsewhere.
    referenced_elsewhere = {adr_id for adr_id, _p, _n, _l, is_own in references if not is_own}
    for adr_id in sorted(definitions):
        if adr_id not in referenced_elsewhere:
            path, lineno = definitions[adr_id][0]
            warnings.append(f"{rel(path)}:{lineno}: {adr_id} is defined but never referenced")

    # 4. Supersession targets must exist.
    for old_id, new_id, path, lineno in supersessions:
        if new_id not in definitions:
            errors.append(
                f"{rel(path)}:{lineno}: superseded by {new_id}, "
                f"which is not defined anywhere"
            )
        elif old_id is not None and new_id == old_id:
            errors.append(
                f"{rel(path)}:{lineno}: {old_id} says it is superseded by itself"
            )

    if warnings and not args.quiet:
        print(f"warnings ({len(warnings)}):")
        for warning in warnings:
            print(f"  {warning}")
        print()

    if errors:
        print(f"errors ({len(errors)}):", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        print(file=sys.stderr)

    if not args.quiet:
        print("ADR reference check")
        print(f"  layout:      {describe_layout()}")
        print(f"  files:       {len(files)} scanned")
        print(f"  ADRs:        {len(definitions)} defined")
        print(
            f"  references:  {len(references)} total "
            f"({len(referenced_elsewhere)} distinct IDs referenced outside their definition; "
            f"known holes allowed: {', '.join(sorted(KNOWN_HOLES))})"
        )
        print(f"  supersedes:  {len(supersessions)} marker(s) checked")
        print(
            f"  result:      {'FAIL' if errors else 'PASS'} "
            f"({len(errors)} error(s), {len(warnings)} warning(s))"
        )

    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
