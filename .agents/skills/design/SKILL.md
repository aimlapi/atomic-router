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
- Mark: `ui/public/favicon.svg` — the AI/ML API mark (hexagon with check cutout from
  `app/components/icon/AppLogoMark.vue`, viewBox `0 0 34 30`) in white on a `#2463EB`
  rounded tile (`rx="8"` at 32×32, mark 24 px wide). The banner lockup uses the same tile +
  mark before the `atomic-router` wordmark; the oversized hexagon outline in the decor
  group is the same shape. Attribution "by AI/ML API" stays in the footer.
- Contrast ≥ 4.5:1 (white on `#2463EB` 5.17:1 ✓, `#3C83F6` on `#0F1114` 5.19:1 ✓,
  `#2463EB` on `#FCFCFC` 5.04:1 ✓, `#6A7181` on `#FCFCFC` 4.77:1 ✓, never `#14181F` on
  `#2463EB` 3.44:1); banner text ≥ 20 px native at 1200/1280 wide (≥ ~14.8 px at GitHub's
  ~888 px README content width).

## Asset map

- `docs/assets/banner/banner.{dark,light}.svg` — 1280×640 sources; `banner-social.png` is the
  dark 1280×640 render → upload to Settings → Social preview.
- `docs/assets/banner/banner-readme.{dark,light}.svg` → `banner-readme.{dark,light}.png`
  (1200×320) → README `<picture>` (`width="1200" height="320"`).
- `docs/assets/admin-ui.png` — admin UI screenshot (1800×852), retaken after UI changes.
- `docs/assets/fonts/Inter-{Regular,Medium,SemiBold,Bold}.ttf` + `Inter-OFL.txt`.
- `scripts/render-banner.mjs` + `scripts/package.json` — SVG → PNG render + assertions.

## Banner recipe

- Canvas 1280×640 (social) or 1200×320 (README, 3.75:1 so it fills GitHub's ~888 px README
  column without reading thin). Safe area — all foreground stays inside: README 56 px
  sides / 20 px top / 16 px bottom; social 72 px sides / 48 px top / 24 px bottom. Wrap
  content in `<g id="foreground">`; only `<g id="decor">` (dot grid `#282C33`/`#E5E7EB`,
  brand glow 22 %/12 %, oversized hexagon outline, 4 px accent-gradient top strip) bleeds.
- Shared system: lockup (brand `#2463EB` tile + white AI/ML API mark + `atomic-router`
  wordmark) → headline (README single line 68 px `One local router for every agent.`;
  social two lines 84 px) with the closing phrase in brand accent (`#3C83F6` dark,
  `#2463EB` light) → 1–2 sub lines (22–28 px) → ≤ 4 chips (`WASM providers`, `MCP + skills`,
  `Local SQLite`, `OpenAI/Anthropic compatible`) → install pill
  (`$ curl -fsSL raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh`) →
  footer URL ↔ "by AI/ML API" (20 px, opposite ends).
- README layout: chips right-aligned in the top row beside the lockup; then full-width
  headline → sub line → install pill → footer. Social keeps one left column: lockup →
  eyebrow (`OPEN SOURCE · APACHE-2.0 · RUST`, social only) → headline → 2 sub lines →
  chips → pill → footer.
- Dark is primary (social); light mirrors it with light tokens (bg `#FCFCFC`, fg `#14181F`,
  muted `#6A7181`, border `#E5E7EB`, white cards, glow 12 %). README pairs them:
  `<picture><source media="(prefers-color-scheme: dark)" srcset="…dark.png"><img src="…light.png" alt="…" width="1200" height="320"></picture>`.
- Every colour must be a listed token (or the accent gradient); text ≥ 20 px native;
  no random hex values. Commit the SVG next to its PNG; edit the SVG, re-render, commit
  both. No remote user-attachment URLs.

## Render & verify

```sh
npm ci --prefix scripts                  # @resvg/resvg-js 2.6.2 (scripts/package.json)
node scripts/render-banner.mjs           # write the three PNGs
node scripts/render-banner.mjs --check   # fail if committed PNGs are stale
```

- Run from the repo root. The script checks SVG `width`/`height`/`viewBox`, font-size
  ≥ 20 px, colour-token allowlist, rendered dimensions, PNG IHDR, PNG signature and
  `< 1,000,000` bytes; renders `<g id="foreground">` alone to assert its ink bounding box
  sits inside the safe area (no clipping); asserts the favicon carries the AI/ML API mark;
  and checks README's hero `<img>` width/height match the rendered README PNG.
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
