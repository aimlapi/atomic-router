import type { JSX } from 'solid-js';

/** Port of aimlapi-front kit/dividers/Divider.vue. */
export function Divider(props: { children?: JSX.Element; class?: string }) {
  return (
    <div class={props.class ?? 'relative'}>
      <div>
        <hr class="absolute top-[50%] left-0 h-0 w-full border-border" />
      </div>
      <div class="relative z-10 flex">
        <span class="mx-auto bg-background px-2 text-xs uppercase text-muted-foreground">{props.children}</span>
      </div>
    </div>
  );
}
