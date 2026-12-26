---
name: design
description: Produce and maintain atomic-router's public visuals and repo presentation — README, banner/social preview, badges, screenshots, docs landing, description/topics and release notes — in the AI/ML API identity. Use when any public-facing README/banner/image/metadata changes. Not for admin UI component work (that is ui/ + the design tokens).
---

# Design

Public presentation: what a visitor sees before reading a line of docs. Every claim must be
true for the current release tag; every visual comes from the tokens below.

## Facts first

- Read `README.md`, `docs/usage.md`, `docs/plugins.md`, `docs/self-hosting.md`,
  `docs/privacy.md`, `config/default.toml` and the latest release before writing a word.
- Every claim links to a doc or file and is true for the current tag — no invented
  numbers, no "fastest", no branch-only feature. Counts drift (admin ops, default plugins,
  catalog sizes): grep the code, don't copy an old README.

## Brand tokens (never invent colors)

Copy from `ui/src/styles/tokens.css` (identical to aimlapi-front); the banner SVGs use the
same palette.

- brand (light) / tile / stroke accent `#2463EB`; brand accent (dark) `#3C83F6`
- dark bg `#0F1114` · card `#14161A` · border `#282C33` · text `#F4F6FA` · body `#C9CFD9` · muted `#9AA1AD`
- light bg `#FCFCFC` · fg `#14181F` · muted `#6A7181` · border `#E5E7EB`
- accent gradient (sparingly) `#D6FFF4 → #84DBFF → #1C38FF → #B0009A → #FF4CE9`
- Font: **Inter** (SIL OFL 1.1, `docs/assets/fonts/`); resvg runs with `loadSystemFonts: false`.
- Mark: `ui/public/favicon.svg` — 3-node glyph on a `#2463EB` rounded tile. Attribution
  "by AI/ML API"; the AI/ML API hexagon is quiet decoration only.
- Contrast ≥ 4.5:1 (white on `#2463EB` 5.17:1 ✓, never `#14181F` on `#2463EB` 3.44:1);
  banner text ≥ 20 px.

## Asset map

- `docs/assets/banner/banner.{dark,light}.svg` — 1280×640 sources; `banner-social.png` is the
  dark 1280×640 render → upload to Settings → Social preview.
- `docs/assets/banner/banner-readme.{dark,light}.svg` → `banner-readme.{dark,light}.png`
  (1280×360) → README `<picture>`.
- `docs/assets/admin-ui.png` — admin UI screenshot (1800×852), retaken after UI changes.
- `docs/assets/fonts/Inter-{Regular,Medium,SemiBold,Bold}.ttf` + `Inter-OFL.txt`.
- `scripts/render-banner.mjs` + `scripts/package.json` — SVG → PNG render + assertions.

## Banner recipe

- Canvas 1280×640 (social) or 1280×360 (README). Safe area: 96 px sides / 72 px top /
  40 px bottom on 640, 80 px sides on 360 — text and mark stay inside; only glow, dot grid
  and the oversized hexagon outline may bleed off the right edge.
- One left-aligned column: lockup (tile + `atomic-router` wordmark) → eyebrow (social only)
  → headline ≤ 6 words / ≤ 44 chars → 1–2 sub lines → ≤ 4 chips → install pill
  (`$ curl -fsSL …/install.sh | sh`) → footer URL + "by AI/ML API".
- Dark is primary (social); light mirrors it with light tokens (glow 12 %, white chips,
  `#E5E7EB` borders). README pairs them:
  `<picture><source media="(prefers-color-scheme: dark)" srcset="…dark.png"><img src="…light.png" alt="…" width="1280" height="360"></picture>`.
- Commit the SVG next to its PNG; edit the SVG, re-render, commit both. No remote
  user-attachment URLs.

## Render & verify

```sh
npm ci --prefix scripts                  # @resvg/resvg-js 2.6.2 (scripts/package.json)
node scripts/render-banner.mjs           # write the three PNGs
node scripts/render-banner.mjs --check   # fail if committed PNGs are stale
```

- Run from the repo root. The script checks SVG `width`/`height`/`viewBox`, rendered
  dimensions, PNG IHDR, PNG signature and `< 1,000,000` bytes.
- Fallback: `npx -y sharp-cli@6.1.2 -i in.svg -o out.png` or `sips -s format png in.svg
  --out out.png` (never `qlmanage`, square canvas).
- Look at both themes before committing: `sips -g pixelWidth -g pixelHeight`, `stat -f%z`,
  `file` says PNG, text pixels present, nothing clipped in the safe area, alt text set.

## README rules

- Keep `README.md` ≤ 150 lines (`wc -l README.md`).
- Order: hero (`<picture>` banner + H1 + one-liner + 4–6 badges) → one-liner paragraph →
  Install (one command) → 60-second quickstart (4 one-line steps + 1 real request) →
  screenshot → What you get table → Why bullets → Plugins table → Skills → Architecture
  mini-diagram → Docs table → Community → License.
- Move detail out: install flags/env/permissions/backup → `docs/self-hosting.md`;
  request/auth/MCP/ports detail → `docs/usage.md`; plugin detail → `docs/plugins.md`.
- Bold-lead bullets, no marketing superlatives, no emoji headers. Every badge URL returns
  200 (`curl -sSL -o /dev/null -w '%{http_code}' <url>`), ≤ 6 badges. Local links resolve
  on the target branch and change in the same PR as the doc.

## Repo metadata checklist

Check with `gh repo view aimlapi/atomic-router --json description,repositoryTopics,homepageUrl`.

- Description (≤ 160 chars): `One local Rust binary for every agent: OpenAI/Anthropic-compatible LLMs, MCP tools, media and skills — every provider a sandboxed WASM plugin.`
- Topics (20 max, lowercase-hyphen): `agents`, `ai-agents`, `ai-gateway`, `anthropic`,
  `claude-code`, `developer-tools`, `llm-gateway`, `llm-router`, `local-first`, `mcp`,
  `mcp-server`, `model-context-protocol`, `openai-compatible`, `openrouter`, `rust`,
  `self-hosted`, `skills`, `wasm`, `wasm-components`, `wasmtime`.
- Apply with `gh repo edit aimlapi/atomic-router --description "…" --add-topic … --remove-topic …`
  — 20 slots, swap, don't append. Homepage stays empty or points to the docs landing once
  GitHub Pages exists.
- Social preview: upload `docs/assets/banner/banner-social.png` in Settings → Social preview
  (manual, no API); then `gh api repos/aimlapi/atomic-router --jq .usesCustomOpenGraphImage`
  is `true`.
- Release notes carry Highlights / Fixes / Upgrade; Discussions templates + a seeded post
  exist; `good first issue` sits on starter tasks; docs landing (when present) has
  `og:image` 1200×630 and `twitter:card summary_large_image`.

## When to update

- Screenshot: after any admin UI change (rebuild `ui/dist`, screenshot the real UI).
- Banner: only on positioning, tagline, palette or bundled-font changes; README claims:
  on any feature/release change, same PR; description/topics: repositioning or quarterly;
  release notes: every tag.
- Never leave a stale screenshot, a dead docs anchor or a PNG that differs from its SVG.

## Done checklist (copy into the PR body)

- [ ] banner SVGs + PNGs rendered; dimensions and size ok; both themes looked at
- [ ] `node scripts/render-banner.mjs --check` exits 0
- [ ] README ≤ 150 lines; install command above the fold; no claim without a link
- [ ] badges ≤ 6 with every URL 200; local links resolve
- [ ] screenshot current (or a retake noted)
- [ ] description ≤ 160 chars, topics ≤ 20 valid, homepage set
- [ ] social preview uploaded (`usesCustomOpenGraphImage: true`)
- [ ] release notes curated; docs landing/social meta in sync

## References

- GitHub docs: [social preview](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/customizing-your-repositorys-social-media-preview) ·
  [topics](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/classifying-your-repository-with-topics) ·
  [repository limits](https://docs.github.com/en/repositories/creating-and-managing-repositories/repository-limits)
- Agent Skills: [anthropics/skills](https://github.com/anthropics/skills) · dated research in `docs/research/`
