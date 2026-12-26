import type { JSX } from 'solid-js';
import { DOCS_LINKS, linkUrl, type DocKey } from '../lib/docs';
import { Icon, cn } from '../uikit';

/** A docs link from the single `lib/docs.ts` map; opens in a new tab (D277). */
export function DocsLink(props: { to: DocKey; children?: JSX.Element; class?: string }) {
  const def = () => DOCS_LINKS[props.to];
  return (
    <a
      href={linkUrl(def())}
      target="_blank"
      rel="noreferrer noopener"
      class={cn('inline-flex items-center gap-1 text-xs font-medium text-brand hover:underline', props.class)}
    >
      {props.children ?? def().label}
      <Icon name="ph:arrow-square-out" class="size-3 shrink-0" aria-hidden="true" />
      <span class="sr-only"> (opens docs in a new tab)</span>
    </a>
  );
}
