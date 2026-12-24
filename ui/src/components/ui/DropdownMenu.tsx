import { Show, createContext, createEffect, createSignal, onCleanup, useContext, type JSX } from 'solid-js';
import { cn } from '../../lib/cn';

const CloseContext = createContext<() => void>(() => {});

export interface DropdownMenuProps {
  trigger: JSX.Element;
  children: JSX.Element;
  class?: string;
  panelClass?: string;
  align?: 'left' | 'right';
}

/** Port of aimlapi-front DropdownMenu: rounded-xl border bg-popover p-1 shadow-lg panel. */
export function DropdownMenu(props: DropdownMenuProps) {
  const [open, setOpen] = createSignal(false);
  let root: HTMLDivElement | undefined;

  createEffect(() => {
    if (!open()) return;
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

  return (
    <div ref={root} class={cn('relative shrink-0', props.class)}>
      <div onClick={() => setOpen((value) => !value)}>{props.trigger}</div>
      <Show when={open()}>
        <CloseContext.Provider value={() => setOpen(false)}>
          <div
            role="menu"
            class={cn(
              'absolute top-full z-30 mt-2 w-max min-w-max rounded-xl border border-border bg-popover p-1 shadow-lg',
              props.align === 'left' ? 'left-0' : 'right-0',
              props.panelClass,
            )}
          >
            {props.children}
          </div>
        </CloseContext.Provider>
      </Show>
    </div>
  );
}

export function DropdownMenuItem(props: {
  onSelect: () => void;
  variant?: 'default' | 'destructive';
  icon?: string;
  class?: string;
  children: JSX.Element;
}) {
  const close = useContext(CloseContext);
  return (
    <button
      type="button"
      role="menuitem"
      class={cn(
        'flex w-full min-w-max items-center gap-2 rounded-lg px-3 py-2 text-left text-sm transition-colors',
        props.variant === 'destructive'
          ? 'text-destructive hover:bg-accent'
          : 'text-foreground hover:bg-accent',
        props.class,
      )}
      onClick={() => {
        close();
        props.onSelect();
      }}
    >
      {props.children}
    </button>
  );
}
