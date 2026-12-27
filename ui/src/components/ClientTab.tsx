import type { JSX } from 'solid-js';
import { DocsLink } from './DocsLink';
import type { DocKey } from '../lib/docs';

/** One Connect page client tab panel (D275): one-line description, docs deep link,
 * `role="tabpanel"` wired to the `connect-tabs` tab button. */
export function ClientTab(props: {
  value: string;
  label: string;
  docs: DocKey;
  description: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <div
      id={`connect-tabs-panel-${props.value}`}
      role="tabpanel"
      aria-labelledby={`connect-tabs-tab-${props.value}`}
      class="flex flex-col gap-4"
    >
      <div class="flex flex-wrap items-start justify-between gap-2">
        <p class="max-w-3xl text-sm text-muted-foreground">{props.description}</p>
        <DocsLink to={props.docs}>Full {props.label} guide →</DocsLink>
      </div>
      {props.children}
    </div>
  );
}
