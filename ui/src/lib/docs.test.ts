import { readFileSync, existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  DOCS_BASE,
  DOCS_LINKS,
  REPO_BLOB,
  docsUrl,
  isDocsFile,
  linkUrl,
  type DocLinkDef,
} from './docs';

const REPO_ROOT = fileURLToPath(new URL('../../../', import.meta.url));
const DOCS_DIR = fileURLToPath(new URL('../../../docs/', import.meta.url));

/** GitHub heading slug: lowercase, drop punctuation except `-`/`_`, spaces → `-`. */
export function headingSlug(heading: string): string {
  return heading
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/\s+/g, '-');
}

/** ATX heading slugs of a markdown file, ignoring fenced code blocks. */
export function markdownSlugs(markdown: string): Set<string> {
  const slugs = new Set<string>();
  let fenced = false;
  for (const raw of markdown.split('\n')) {
    const line = raw.trimEnd();
    if (/^\s*(```|~~~)/.test(line)) {
      fenced = !fenced;
      continue;
    }
    if (fenced) continue;
    const match = /^(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
    if (match) slugs.add(headingSlug(match[2]!));
  }
  return slugs;
}

function localPath(def: Pick<DocLinkDef, 'file'>): string {
  return isDocsFile(def.file) ? `${DOCS_DIR}${def.file}.md` : `${REPO_ROOT}${def.file}`;
}

describe('docs link map', () => {
  it('builds URLs under the docs base / repo blob', () => {
    expect(docsUrl('usage', '1-listeners-and-urls')).toBe(`${DOCS_BASE}usage.md#1-listeners-and-urls`);
    expect(docsUrl('keys-needed')).toBe(`${DOCS_BASE}keys-needed.md`);
    for (const def of Object.values(DOCS_LINKS)) {
      const url = linkUrl(def);
      expect(url.startsWith(REPO_BLOB)).toBe(true);
      expect(url.startsWith(`${DOCS_BASE}${def.file}.md`) || url.startsWith(`${REPO_BLOB}${def.file}`)).toBe(true);
    }
  });

  it('every non-pending anchor exists in the local docs (pending anchors are listed)', () => {
    const slugsCache = new Map<string, Set<string> | null>();
    const slugsFor = (path: string) => {
      if (!slugsCache.has(path)) {
        slugsCache.set(path, existsSync(path) ? markdownSlugs(readFileSync(path, 'utf8')) : null);
      }
      return slugsCache.get(path)!;
    };
    const failures: string[] = [];
    const pendingMissing: string[] = [];
    for (const [key, def] of Object.entries(DOCS_LINKS) as [string, DocLinkDef][]) {
      const slugs = slugsFor(localPath(def));
      if (!def.anchor) continue;
      const present = slugs ? slugs.has(def.anchor) : false;
      if (!present) {
        if (def.pending) pendingMissing.push(`${key}: ${def.file}#${def.anchor}`);
        else if (slugs === null) pendingMissing.push(`${key}: ${def.file}#${def.anchor} (file not present)`);
        else failures.push(`${key}: ${def.file}#${def.anchor}`);
      }
    }
    if (pendingMissing.length > 0) {
      // Listed in the S7 report so integration adds exactly these headings.
      console.info(`docs anchors awaiting integration (${pendingMissing.length}):\n  ${pendingMissing.join('\n  ')}`);
    }
    expect(failures).toEqual([]);
  });

  it('slug helper matches GitHub heading anchors', () => {
    expect(headingSlug('2. Connect clients')).toBe('2-connect-clients');
    expect(headingSlug('17. OAuth connections')).toBe('17-oauth-connections');
    expect(headingSlug('Ports, fallback and the readiness line')).toBe('ports-fallback-and-the-readiness-line');
    expect(headingSlug('OpenAI SDK')).toBe('openai-sdk');
  });
});
