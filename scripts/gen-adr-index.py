#!/usr/bin/env python3
"""Generate docs/decisions.md — the ADR index — from docs/decisions/*.md.

The decision log is a tree:

    docs/decisions/<cluster>.md   one file per semantic cluster, each holding
                                  `### D<n>. Title...` entry headings
    docs/decisions.md             the generated index (this script's output)

The generated region is delimited by HTML comment markers so a hand-authored
preamble (and anything after the region) survives regeneration verbatim:

    <!-- BEGIN GENERATED -->
    ...everything here is owned by this script...
    <!-- END GENERATED -->

An entry heading may end with a trailing italic parenthetical status note,
e.g. `### D128. Title *(superseded by D130 — reason)*`, and/or a `⚑` reversal
flag. The generator strips the status from the displayed title and renders it
after the title; the anchor is computed from the exact heading text (including
the status suffix and flag), using GitHub's heading-slug rules.

Usage:
    scripts/gen-adr-index.py            # write docs/decisions.md
    scripts/gen-adr-index.py --check    # CI mode: diff only, non-zero if stale

Python 3 standard library only. Runs from any working directory.
"""

import argparse
import difflib
import re
import sys
from pathlib import Path

BEGIN = "<!-- BEGIN GENERATED -->"
END = "<!-- END GENERATED -->"

# A definition heading inside a cluster file: "### D259. Title...".
DEF_RE = re.compile(r"^###\s+(D\d+)\.\s+(.*?)\s*$")
# Any markdown heading (used for the cluster title and for slug collisions).
HEADING_RE = re.compile(r"^#{1,6}\s+(.*?)\s*$")
# A trailing italic parenthetical is treated as the entry's status note.
STATUS_RE = re.compile(r"\*\((.*?)\)\*\s*$")

REPO_ROOT = Path(__file__).resolve().parent.parent
DECISIONS_DIR = REPO_ROOT / "docs" / "decisions"
INDEX_PATH = REPO_ROOT / "docs" / "decisions.md"

DEFAULT_PREAMBLE = """# atomic-router — Decisions

The ADR log. Append-only: an entry is never edited once written; a later entry supersedes
it and says so. One entry per decision, numbered `D1`, `D2`, … Statements of intent live
in the cluster files; `spec/` is where the mechanism is drawn.

**This file is a generated index.** The entries live in `docs/decisions/<cluster>.md`, one
file per semantic cluster. Edit the owning cluster file, then run
`scripts/gen-adr-index.py` (CI runs it with `--check`). Do not hand-edit the region
between the generated markers below.

Rules:

1. **ADR IDs are permanent addresses.** `D<n>` stays `D<n>` forever, wherever it lives;
   never renumber, never reuse. Cross-reference by ID, never by file path.
2. **This index is non-authoritative.** It holds pointers and status, never reasoning.
3. **Append-only; supersede, never edit.** A new decision gets the next free `D<n>` in the
   semantically appropriate cluster file; a changed decision is superseded by a new entry
   (its old heading may carry a trailing `*(superseded by D<n> — reason)*` note). The old
   body stays.
4. **Where to start.** Read `docs/architecture.md` for the consolidated design, then open
   the cluster file the ID points to (or the index below) for the reasoning.

<!-- BEGIN GENERATED -->
<!-- END GENERATED -->
"""


def gh_slug(heading_text):
    """GitHub-flavoured anchor slug for a heading's full text.

    github-slugger rules: lowercase; delete every character that is not a
    letter, mark, decimal digit, connector punctuation (`_`), `-` or space;
    replace *each* space with `-` (do not collapse whitespace).
    """
    slug = heading_text.lower()
    slug = re.sub(r"[^\w\s-]", "", slug, flags=re.UNICODE)
    slug = slug.replace(" ", "-")
    return slug


def assign_slug(base, seen):
    """Return the per-file unique slug, appending -1, -2 on collision."""
    count = seen.get(base, 0)
    slug = base if count == 0 else f"{base}-{count}"
    seen[base] = count + 1
    return slug


def cluster_title(path, fallback_title):
    """Human title from the file's first `#`/`##` heading; else the filename."""
    if fallback_title:
        return fallback_title
    return path.stem.replace("-", " ").replace("_", " ").title()


def parse_cluster(path):
    """Return (title, [entry, ...]) for one cluster file."""
    lines = path.read_text(encoding="utf-8").splitlines()
    entries = []
    title = None
    seen_slugs = {}

    for line in lines:
        heading_match = HEADING_RE.match(line)
        if not heading_match:
            continue
        heading_text = heading_match.group(1)
        if title is None and re.match(r"^#{1,2}\s+", line):
            title = heading_text

        def_match = DEF_RE.match(line)
        if not def_match:
            # Register non-entry headings too, for exact slug collision parity.
            assign_slug(gh_slug(heading_text), seen_slugs)
            continue

        adr_id, rest = def_match.group(1), def_match.group(2)

        status = None
        status_match = STATUS_RE.search(rest)
        if status_match:
            status = status_match.group(1).strip()
            rest = STATUS_RE.sub("", rest).strip()

        flagged = "⚑" in rest
        title_text = rest.replace("⚑", "").strip()

        # The anchor comes from the exact heading text as rendered, including
        # any status suffix and flag.
        anchor = assign_slug(gh_slug(heading_text), seen_slugs)

        entries.append(
            {
                "id": adr_id,
                "title": title_text,
                "flagged": flagged,
                "status": status,
                "anchor": anchor,
                "file": path.name,
            }
        )

    entries.sort(key=lambda e: int(e["id"][1:]))
    return cluster_title(path, title), entries


def escape_title(text):
    """Escape square brackets so a title cannot become a Markdown link."""
    return text.replace("[", "\\[").replace("]", "\\]")


def render_generated_region(clusters):
    """Render the lines between the markers (markers included)."""
    out = [BEGIN, ""]

    for title, entries in clusters:
        out.append(f"## {title}")
        out.append("")
        if not entries:
            out.append("*(no entries)*")
            out.append("")
            continue
        for entry in entries:
            link = f"decisions/{entry['file']}#{entry['anchor']}"
            parts = [f"- [{entry['id']}]({link}) — {escape_title(entry['title'])}"]
            if entry["flagged"]:
                parts.append(" ⚑")
            if entry["status"]:
                parts.append(f" — *status: {entry['status']}*")
            out.append("".join(parts))
        out.append("")

    out.append(END)
    return "\n".join(out)


def splice(existing_text, generated):
    """Replace the marked region in `existing_text`, preserving everything else."""
    start = existing_text.index(BEGIN)
    stop = existing_text.index(END) + len(END)
    return existing_text[:start] + generated + existing_text[stop:]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="do not write; exit non-zero and print a diff if the index is stale",
    )
    args = parser.parse_args()

    if not DECISIONS_DIR.is_dir():
        print(
            f"docs/decisions/ does not exist — the corpus is still in the "
            f"single-file layout ({INDEX_PATH.relative_to(REPO_ROOT)}).\n"
            f"Nothing to generate. Split the ADRs into docs/decisions/<cluster>.md first.",
            file=sys.stderr,
        )
        return 1

    cluster_files = sorted(path for path in DECISIONS_DIR.glob("*.md") if path.is_file())
    if not cluster_files:
        print(f"error: no *.md cluster files in {DECISIONS_DIR}", file=sys.stderr)
        return 1

    clusters = [parse_cluster(path) for path in cluster_files]

    # Duplicate definitions across (or within) cluster files are an error.
    seen_ids = {}
    duplicates = []
    for path, (_, entries) in zip(cluster_files, clusters):
        for entry in entries:
            if entry["id"] in seen_ids:
                duplicates.append(f"{entry['id']} in {seen_ids[entry['id']]} and {path.name}")
            else:
                seen_ids[entry["id"]] = path.name
    if duplicates:
        print("error: duplicate ADR definitions:", file=sys.stderr)
        for dup in duplicates:
            print(f"  {dup}", file=sys.stderr)
        return 1

    generated = render_generated_region(clusters)

    if INDEX_PATH.exists():
        existing = INDEX_PATH.read_text(encoding="utf-8")
        if BEGIN not in existing or END not in existing:
            print(
                f"error: {INDEX_PATH.relative_to(REPO_ROOT)} exists but has no generated-region "
                f"markers, so it will not be overwritten.\n\n"
                f"Add these two lines where the generated index should go, then re-run:\n\n"
                f"    {BEGIN}\n"
                f"    {END}\n",
                file=sys.stderr,
            )
            return 1
        new_text = splice(existing, generated)
    else:
        existing = None
        new_text = splice(DEFAULT_PREAMBLE, generated)

    if args.check:
        current = existing if existing is not None else ""
        if current == new_text:
            print(f"ADR index is up to date ({len(cluster_files)} cluster file(s)).")
            return 0
        diff = difflib.unified_diff(
            current.splitlines(keepends=True),
            new_text.splitlines(keepends=True),
            fromfile="docs/decisions.md (on disk)",
            tofile="docs/decisions.md (generated)",
        )
        sys.stderr.writelines(diff)
        print(
            "\nerror: ADR index is stale. Run scripts/gen-adr-index.py to regenerate.",
            file=sys.stderr,
        )
        return 1

    INDEX_PATH.write_text(new_text, encoding="utf-8")
    total = sum(len(entries) for _title, entries in clusters)
    print(
        f"wrote {INDEX_PATH.relative_to(REPO_ROOT)} "
        f"({total} ADR(s) across {len(cluster_files)} cluster file(s))"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
