import { Show, createSignal, onCleanup, onMount, type JSX } from 'solid-js';
import { tv, type VariantProps } from 'tailwind-variants';
import { cn } from '../lib/cn';

// Ported from aimlapi-front kit/tooltips/Tooltip.vue (click popover panel).
const theme = tv({
  slots: {
    trigger: 'outline-hidden',
    panel: 'absolute z-50 w-full',
  },
  variants: {
    position: {
      top: { panel: 'bottom-full left-0 origin-bottom-left' },
      bottom: { panel: 'top-full origin-top-left' },
      left: { panel: 'left-0 origin-right' },
      'top-right': { panel: 'left-full bottom-0 origin-bottom-left' },
    },
  },
  defaultVariants: { position: 'bottom' },
});

export function Tooltip(props: {
  position?: NonNullable<VariantProps<typeof theme>['position']>;
  fast?: boolean;
  trigger: JSX.Element;
  children: JSX.Element | ((close: () => void) => JSX.Element);
  class?: string;
  panelClass?: string;
}) {
  const [open, setOpen] = createSignal(false);
  let root: HTMLDivElement | undefined;
  const close = () => setOpen(false);

  onMount(() => {
    const onPointer = (event: MouseEvent) => {
      if (root && !root.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false);
    };
    document.addEventListener('mousedown', onPointer);
    document.addEventListener('keydown', onKey);
    onCleanup(() => {
      document.removeEventListener('mousedown', onPointer);
      document.removeEventListener('keydown', onKey);
    });
  });

  const styles = () => theme({ position: props.position });
  return (
    <div ref={root} class="relative flex">
      <button type="button" class={styles().trigger()} onClick={() => setOpen((v) => !v)}>
        {props.trigger}
      </button>
      <Show when={open()}>
        <div
          class={cn(
            styles().panel(),
            'transition duration-200 ease-out motion-reduce:transition-none',
            props.panelClass,
          )}
        >
          {typeof props.children === 'function' ? props.children(close) : props.children}
        </div>
      </Show>
    </div>
  );
}
