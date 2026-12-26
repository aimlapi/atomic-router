# Scripts

All scripts are Python 3 standard library only (unless noted) and can be run from any
working directory.

## ADR tree

The decision log lives in `docs/decisions/NN-<topic>.md`; `docs/decisions.md` is its
generated index.

```sh
python3 scripts/gen-adr-index.py           # regenerate docs/decisions.md from the clusters
python3 scripts/gen-adr-index.py --check   # exit 1 + unified diff if the index is stale
python3 scripts/check-adr-refs.py          # validate ADR definitions/references/supersessions
python3 scripts/check-adr-refs.py --quiet  # errors only (CI mode)
```

`gen-adr-index.py` rewrites only the region between `<!-- BEGIN GENERATED -->` and
`<!-- END GENERATED -->` in `docs/decisions.md`, preserving the hand-written preamble. It
exits 1 if `docs/decisions/` is missing/empty, a definition is duplicated, or the markers
are missing.

`check-adr-refs.py` scans `docs/**`, `spec/**`, `skills/**`, `.agents/**`, `.github/**`,
`AGENTS.md`, `CLAUDE.md`, `README.md`, `CONTRIBUTING.md` and `llms.txt`. It errors on
duplicate definitions, unresolved `D<n>` references (except the documented holes `D163` and
`D164`), and `superseded by D<n>` markers naming a missing ADR; defined-but-unreferenced
ADRs are warnings. Exits 1 only on errors.
