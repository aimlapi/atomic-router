import { Show, type JSX } from 'solid-js';
import { cn } from '../lib/cn';

/** Port of aimlapi-front kit/spinners/Skeleton.vue (+ base/BasePlaceLoad). */
export function Skeleton(props: {
  loading?: boolean;
  as?: string;
  class?: string;
  children?: JSX.Element;
}) {
  return (
    <Show
      when={props.loading}
      fallback={props.children}
    >
      <div class={cn('shimmer rounded-md bg-muted', props.class)}>{props.children ? <div class="invisible">{props.children}</div> : null}</div>
    </Show>
  );
}

export function SkeletonLine(props: { class?: string }) {
  return <div class={cn('animate-pulse rounded-md bg-muted h-4 w-full', props.class)} />;
}
