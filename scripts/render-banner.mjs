#!/usr/bin/env node
// Render docs/assets/banner/*.svg to the committed PNGs and assert their size.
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
const FONT_FILES = ['Inter-Regular.ttf', 'Inter-Medium.ttf', 'Inter-SemiBold.ttf', 'Inter-Bold.ttf'].map((name) =>
  path.join(FONT_DIR, name),
);
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

// Every SVG source in docs/assets/banner and its expected canvas.
const SOURCES = [
  { file: 'banner.dark.svg', width: 1280, height: 640 },
  { file: 'banner.light.svg', width: 1280, height: 640 },
  { file: 'banner-readme.dark.svg', width: 1280, height: 360 },
  { file: 'banner-readme.light.svg', width: 1280, height: 360 },
];

// SVG source -> committed PNG output.
const RENDERS = [
  { src: 'banner.dark.svg', out: 'banner-social.png', width: 1280, height: 640 },
  { src: 'banner-readme.dark.svg', out: 'banner-readme.dark.png', width: 1280, height: 360 },
  { src: 'banner-readme.light.svg', out: 'banner-readme.light.png', width: 1280, height: 360 },
];

const check = process.argv.includes('--check');
const failures = [];
const fail = (message) => failures.push(message);

for (const font of FONT_FILES) {
  if (!existsSync(font)) fail(`missing font file: ${path.relative(ROOT, font)}`);
}

for (const { file, width, height } of SOURCES) {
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
    const rendered = new Resvg(svg, {
      font: { fontFiles: FONT_FILES, loadSystemFonts: false, defaultFontFamily: 'Inter' },
      fitTo: { mode: 'original' },
    }).render();
    const png = rendered.asPng();

    if (rendered.width !== job.width || rendered.height !== job.height) {
      fail(`${job.src}: rendered ${rendered.width}x${rendered.height}, expected ${job.width}x${job.height}`);
    }
    if (!png.subarray(0, 8).equals(PNG_SIGNATURE)) fail(`${job.src}: output is not a PNG`);
    if (png.length >= MAX_BYTES) fail(`${job.src}: ${png.length} bytes is not < ${MAX_BYTES}`);
    const ihdrWidth = png.readUInt32BE(16);
    const ihdrHeight = png.readUInt32BE(20);
    if (ihdrWidth !== job.width || ihdrHeight !== job.height) {
      fail(`${job.src}: PNG IHDR ${ihdrWidth}x${ihdrHeight}, expected ${job.width}x${job.height}`);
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
}

if (failures.length > 0) {
  for (const message of failures) console.error(`FAIL ${message}`);
  process.exit(1);
}
console.log(check ? 'banners verified' : 'banners rendered');
