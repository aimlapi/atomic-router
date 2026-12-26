import type { JSX } from 'solid-js';
import { FloatingTooltip, Icon } from '../uikit';

/** A `?` hint for a one-sentence definition, on hover + focus; never the only help (D277). */
export function HelpHint(props: { label: string; children: JSX.Element }) {
  return (
    <FloatingTooltip
      trigger={
        <button
          type="button"
          aria-label={props.label}
          class="inline-flex size-5 shrink-0 items-center justify-center rounded-full text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus-ring/40"
        >
          <Icon name="ph:question" class="size-3.5" />
        </button>
      }
    >
      {props.children}
    </FloatingTooltip>
  );
}
