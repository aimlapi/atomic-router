import { Show, createContext, createEffect, createSignal, onCleanup, useContext, type JSX } from 'solid-js';
import { cn } from '../../lib/cn';
import { focusRing } from './button-variants';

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
  let triggerHost: HTMLDivElement | undefined;
  let menu: HTMLDivElement | undefined;

  const trigger = () => (triggerHost?.firstElementChild as HTMLElement | null) ?? null;
  const items = () => Array.from(menu?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? []);
  const focusItem = (index: number) => {
    const list = items();
    if (list.length === 0) return;
    list[(index + list.length) % list.length]?.focus();
  };

  // Expose the menu state on the (opaque) trigger element for assistive tech.
  createEffect(() => {
    const el = trigger();
    if (!el) return;
    el.setAttribute('aria-haspopup', 'menu');
    el.setAttribute('aria-expanded', String(open()));
  });

  createEffect(() => {
    if (!open()) return;
    queueMicrotask(() => focusItem(0));
    const onPointer = (event: MouseEvent) => {
      if (root && !root.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      const list = items();
      const current = list.indexOf(document.activeElement as HTMLElement);
      if (event.key === 'Escape') {
        setOpen(false);
        trigger()?.focus();
      } else if (event.key === 'ArrowDown') {
        event.preventDefault();
        focusItem(current + 1);
      } else if (event.key === 'ArrowUp') {
        event.preventDefault();
        focusItem(current < 0 ? list.length - 1 : current - 1);
      } else if (event.key === 'Home') {
        event.preventDefault();
        focusItem(0);
      } else if (event.key === 'End') {
        event.preventDefault();
        focusItem(list.length - 1);
      }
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
      <div
        ref={triggerHost}
        class="contents"
        onClick={() => setOpen((value) => !value)}
        onKeyDown={(event) => {
          if (!open() && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
            event.preventDefault();
            setOpen(true);
          }
        }}
      >
        {props.trigger}
      </div>
      <Show when={open()}>
        <CloseContext.Provider value={() => setOpen(false)}>
          <div
            ref={menu}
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
      tabIndex={-1}
      class={cn(
        'flex w-full min-w-max items-center gap-2 rounded-lg px-3 py-2 text-left text-sm transition-colors',
        props.variant === 'destructive'
          ? 'text-destructive hover:bg-accent'
          : 'text-foreground hover:bg-accent',
        focusRing,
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
