#!/usr/bin/env node
// Render docs/assets/banner/*.svg to the committed PNGs and assert their geometry.
//
//   npm ci --prefix scripts          # installs @resvg/resvg-js 2.6.2 (scripts/package.json)
//   node scripts/render-banner.mjs   # write the PNGs
//   node scripts/render-banner.mjs --check   # fail if committed PNGs differ from a fresh render
//
// Fonts are bundled in docs/assets/fonts/ (Inter, SIL OFL 1.1) and loaded explicitly —
// no system fonts, so the output is identical on macOS, Linux and CI.
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const BANNER_DIR = path.join(ROOT, 'docs/assets/banner');
const FONT_DIR = path.join(ROOT, 'docs/assets/fonts');
const MAX_BYTES = 1_000_000;
const MIN_TEXT_PX = 20;
const FONT_FILES = ['Inter-Regular.ttf', 'Inter-Medium.ttf', 'Inter-SemiBold.ttf', 'Inter-Bold.ttf'].map((name) =>
  path.join(FONT_DIR, name),
);
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const FONT_OPTIONS = { font: { fontFiles: FONT_FILES, loadSystemFonts: false, defaultFontFamily: 'Inter' } };

// Every colour used by the banner SVGs must come from the aimlapi UI kit tokens
// (ui/src/uikit/tokens.css) plus the brand accent gradient. No ad-hoc colours.
const ALLOWED_COLORS = new Set(
  [
    // dark
    '#0f1114', '#14161a', '#282c33', '#f4f6fa', '#c9cfd9', '#9aa1ad',
    // light
    '#fcfcfc', '#14181f', '#6a7181', '#e5e7eb', '#ffffff',
    // brand
    '#2463eb', '#3c83f6',
    // accent gradient (used sparingly: 4 px top strip)
    '#d6fff4', '#84dbff', '#1c38ff', '#b0009a', '#ff4ce9',
  ].map((color) => color.toLowerCase()),
);

// Every SVG source in docs/assets/banner, its expected canvas and safe area.
// "foreground" (everything inside <g id="foreground">: lockup, text, chips, pills)
// must stay inside the safe area; only <g id="decor"> (dot grid, glow, hexagon
// outline, gradient strip) may bleed to the canvas edge.
const SOURCES = [
  { file: 'banner.dark.svg', width: 1280, height: 640, safe: { left: 72, right: 72, top: 48, bottom: 24 } },
  { file: 'banner.light.svg', width: 1280, height: 640, safe: { left: 72, right: 72, top: 48, bottom: 24 } },
  { file: 'banner-readme.dark.svg', width: 1200, height: 320, safe: { left: 56, right: 56, top: 20, bottom: 16 } },
  { file: 'banner-readme.light.svg', width: 1200, height: 320, safe: { left: 56, right: 56, top: 20, bottom: 16 } },
];

// SVG source -> committed PNG output + the safe area its foreground must respect.
const RENDERS = [
  { src: 'banner.dark.svg', out: 'banner-social.png', width: 1280, height: 640, safe: { left: 72, right: 72, top: 48, bottom: 24 } },
  { src: 'banner-readme.dark.svg', out: 'banner-readme.dark.png', width: 1200, height: 320, safe: { left: 56, right: 56, top: 20, bottom: 16 } },
  { src: 'banner-readme.light.svg', out: 'banner-readme.light.png', width: 1200, height: 320, safe: { left: 56, right: 56, top: 20, bottom: 16 } },
];

const MARK_HEX_D = 'M33.6575 13.218';
const MARK_CHECK_D = 'M9.99264 19.9863';

const check = process.argv.includes('--check');
const failures = [];
const fail = (message) => failures.push(message);

for (const font of FONT_FILES) {
  if (!existsSync(font)) fail(`missing font file: ${path.relative(ROOT, font)}`);

  // The admin UI favicon must carry the AI/ML API mark (hexagon + check cutout) on the brand tile.
  const faviconPath = path.join(ROOT, 'ui/public/favicon.svg');
  if (!existsSync(faviconPath)) {
    fail('missing ui/public/favicon.svg');
  } else {
    const favicon = readFileSync(faviconPath, 'utf8');
    if (!/<svg[^>]*\bviewBox="0 0 32 32"/.test(favicon)) fail('ui/public/favicon.svg: expected viewBox="0 0 32 32"');
    if (!favicon.includes(MARK_HEX_D) || !favicon.includes(MARK_CHECK_D)) {
      fail('ui/public/favicon.svg: must use the AI/ML API mark (hexagon + check)');
    }
    if (!favicon.includes('#2463EB')) fail('ui/public/favicon.svg: expected the #2463EB brand tile');
  }
}

for (const { file, width, height, safe } of SOURCES) {
  const svgPath = path.join(BANNER_DIR, file);
  if (!existsSync(svgPath)) {
    fail(`missing SVG source: docs/assets/banner/${file}`);
    continue;
  }
  const svg = readFileSync(svgPath, 'utf8');
  const tag = svg.match(/<svg[^>]*\bwidth="(\d+)"[^>]*\bheight="(\d+)"/);
  const viewBox = svg.match(/<svg[^>]*\bviewBox="0 0 (\d+) (\d+)"/);
  if (!tag || Number(tag[1]) !== width || Number(tag[2]) !== height) {
    fail(`docs/assets/banner/${file}: expected width="${width}" height="${height}"`);
  }
  if (!viewBox || Number(viewBox[1]) !== width || Number(viewBox[2]) !== height) {
    fail(`docs/assets/banner/${file}: expected viewBox="0 0 ${width} ${height}"`);
  }
  for (const match of svg.matchAll(/\bfont-size="([\d.]+)"/g)) {
    if (Number(match[1]) < MIN_TEXT_PX) {
      fail(`docs/assets/banner/${file}: font-size ${match[1]} < ${MIN_TEXT_PX}px minimum`);
    }
  }
  for (const match of svg.matchAll(/#[0-9a-fA-F]{6}\b/g)) {
    if (!ALLOWED_COLORS.has(match[0].toLowerCase())) {
      fail(`docs/assets/banner/${file}: colour ${match[0]} is not an aimlapi UI kit token`);
    }
  }
  if (!/<g id="foreground">[\s\S]*<\/g>/.test(svg)) fail(`docs/assets/banner/${file}: missing <g id="foreground">`);
  if (safe.left < 0 || safe.right < 0 || safe.top < 0 || safe.bottom < 0) fail(`docs/assets/banner/${file}: bad safe area`);
}

if (failures.length === 0) {
  let Resvg;
  try {
    ({ Resvg } = await import('@resvg/resvg-js'));
  } catch (error) {
    if (error?.code !== 'ERR_MODULE_NOT_FOUND') throw error;
    console.error('Missing @resvg/resvg-js. Run: npm ci --prefix scripts');
    process.exit(1);
  }

  for (const job of RENDERS) {
    const svg = readFileSync(path.join(BANNER_DIR, job.src), 'utf8');
    const png = new Resvg(svg, { ...FONT_OPTIONS, fitTo: { mode: 'original' } }).render().asPng();
    const full = new Resvg(svg, { ...FONT_OPTIONS, fitTo: { mode: 'original' } }).render();

    if (full.width !== job.width || full.height !== job.height) {
      fail(`${job.src}: rendered ${full.width}x${full.height}, expected ${job.width}x${job.height}`);
    }
    if (!png.subarray(0, 8).equals(PNG_SIGNATURE)) fail(`${job.src}: output is not a PNG`);
    if (png.length >= MAX_BYTES) fail(`${job.src}: ${png.length} bytes is not < ${MAX_BYTES}`);
    const ihdrWidth = png.readUInt32BE(16);
    const ihdrHeight = png.readUInt32BE(20);
    if (ihdrWidth !== job.width || ihdrHeight !== job.height) {
      fail(`${job.src}: PNG IHDR ${ihdrWidth}x${ihdrHeight}, expected ${job.width}x${job.height}`);
    }

    // Render the foreground alone on a transparent canvas and measure its ink bounds:
    // every text/mark/chip/pill pixel must sit inside the safe area (nothing clipped).
    const foreground = svg.match(/<g id="foreground">([\s\S]*?)<\/g>/);
    if (!foreground) {
      fail(`${job.src}: could not extract <g id="foreground">`);
    } else {
      if (/<g[\s>]/.test(foreground[1])) fail(`${job.src}: <g id="foreground"> must not contain nested <g>`);
      const fgSvg = `<svg xmlns="http://www.w3.org/2000/svg" width="${job.width}" height="${job.height}" viewBox="0 0 ${job.width} ${job.height}">${foreground[1]}</svg>`;
      const fg = new Resvg(fgSvg, { ...FONT_OPTIONS, fitTo: { mode: 'original' } }).render();
      const pixels = fg.pixels;
      let minX = job.width;
      let minY = job.height;
      let maxX = -1;
      let maxY = -1;
      for (let y = 0; y < fg.height; y += 1) {
        for (let x = 0; x < fg.width; x += 1) {
          if (pixels[(y * fg.width + x) * 4 + 3] > 0) {
            if (x < minX) minX = x;
            if (x > maxX) maxX = x;
            if (y < minY) minY = y;
            if (y > maxY) maxY = y;
          }
        }
      }
      if (maxX < 0) {
        fail(`${job.src}: foreground rendered empty`);
      } else {
        const bounds = { left: minX, top: minY, right: job.width - 1 - maxX, bottom: job.height - 1 - maxY };
        if (minX < job.safe.left) fail(`${job.src}: foreground left ${minX} < safe ${job.safe.left}`);
        if (bounds.right < job.safe.right) fail(`${job.src}: foreground right margin ${bounds.right} < safe ${job.safe.right}`);
        if (minY < job.safe.top) fail(`${job.src}: foreground top ${minY} < safe ${job.safe.top}`);
        if (bounds.bottom < job.safe.bottom) fail(`${job.src}: foreground bottom margin ${bounds.bottom} < safe ${job.safe.bottom}`);
      }
    }

    const outPath = path.join(BANNER_DIR, job.out);
    if (check) {
      if (!existsSync(outPath)) {
        fail(`missing committed PNG: docs/assets/banner/${job.out} (run node scripts/render-banner.mjs)`);
        continue;
      }
      const committed = readFileSync(outPath);
      if (committed.length !== png.length || !committed.equals(png)) {
        fail(`docs/assets/banner/${job.out} is stale (run node scripts/render-banner.mjs and commit)`);
        continue;
      }
      console.log(`ok   docs/assets/banner/${job.out}  ${job.width}x${job.height}  ${png.length} bytes`);
    } else {
      writeFileSync(outPath, png);
      console.log(`wrote docs/assets/banner/${job.out}  ${job.width}x${job.height}  ${png.length} bytes`);
    }
  }

  // README hero <picture> must declare the README PNG dimensions.
  const readmePath = path.join(ROOT, 'README.md');
  const readme = readFileSync(readmePath, 'utf8');
  const hero = readme.match(
    /<img src="docs\/assets\/banner\/banner-readme\.light\.png"[^>]*\bwidth="(\d+)"[^>]*\bheight="(\d+)"/,
  );
  if (!hero) fail('README.md: missing banner-readme.light.png hero <img>');
  else {
    const readmeJob = RENDERS.find((job) => job.out === 'banner-readme.light.png');
    if (Number(hero[1]) !== readmeJob.width || Number(hero[2]) !== readmeJob.height) {
      fail(`README.md: hero <img> is width="${hero[1]}" height="${hero[2]}", expected ${readmeJob.width}x${readmeJob.height}`);
    }
  }
  if (!readme.includes('srcset="docs/assets/banner/banner-readme.dark.png"')) {
    fail('README.md: missing banner-readme.dark.png hero <source>');
  }
}

if (failures.length > 0) {
  for (const message of failures) console.error(`FAIL ${message}`);
  process.exit(1);
}
console.log(check ? 'banners verified' : 'banners rendered');
