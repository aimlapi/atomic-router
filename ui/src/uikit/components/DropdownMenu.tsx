import { Show, createContext, createEffect, createSignal, onCleanup, splitProps, useContext, type JSX } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

const CloseContext = createContext<() => void>(() => {});

/** Port of aimlapi-front ui/DropdownMenuButton.vue. */
export function DropdownMenuButton(props: {
  size?: 'md' | 'sm';
  variant?: 'outline' | 'ghost';
  icon?: 'vertical' | 'horizontal';
  disabled?: boolean;
  class?: string;
  'aria-label'?: string;
  'aria-expanded'?: boolean;
  'aria-haspopup'?: JSX.AriaAttributes['aria-haspopup'];
  onClick?: (event: MouseEvent) => void;
}) {
  const [local, rest] = splitProps(props, ['size', 'variant', 'icon', 'disabled', 'class', 'onClick']);
  const size = () => local.size ?? 'md';
  const variant = () => local.variant ?? 'outline';
  const icon = () => local.icon ?? 'vertical';
  return (
    <button
      type="button"
      disabled={local.disabled}
      onClick={local.onClick}
      class={cn(
        'inline-flex shrink-0 items-center justify-center text-muted-foreground outline-none transition-colors focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50 disabled:hover:bg-transparent',
        variant() === 'outline' && 'border border-border hover:bg-accent',
        variant() === 'ghost' && 'hover:bg-muted',
        size() === 'md' && 'h-8 w-8',
        size() === 'sm' && 'h-6 w-6',
        variant() === 'outline' && size() === 'md' && 'rounded-lg',
        variant() === 'outline' && size() === 'sm' && 'rounded-md',
        variant() === 'ghost' && 'rounded-md',
        local.class,
      )}
      {...rest}
    >
      <Icon
        name={icon() === 'horizontal' ? 'ph:dots-three-bold' : 'ph:dots-three-vertical-bold'}
        class={cn(
          'text-foreground',
          icon() === 'horizontal' && 'rotate-90',
          size() === 'md' && (icon() === 'horizontal' ? 'size-5' : 'size-4'),
          size() === 'sm' && 'size-3',
        )}
      />
    </button>
  );
}

export interface DropdownMenuProps {
  trigger?: JSX.Element;
  triggerLabel?: string;
  buttonSize?: 'md' | 'sm';
  buttonVariant?: 'outline' | 'ghost';
  buttonIcon?: 'vertical' | 'horizontal';
  buttonDisabled?: boolean;
  buttonClass?: string;
  panelClass?: string;
  rootClass?: string;
  align?: 'left' | 'right';
  children: JSX.Element;
}

/** Port of aimlapi-front ui/DropdownMenu.vue (panel + trigger button, outside click, keyboard). */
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
    <div ref={root} class={cn('relative shrink-0', props.rootClass)}>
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
        <Show
          when={props.trigger}
          fallback={
            <DropdownMenuButton
              size={props.buttonSize}
              variant={props.buttonVariant}
              icon={props.buttonIcon}
              disabled={props.buttonDisabled}
              class={props.buttonClass}
              aria-label={props.triggerLabel ?? 'Actions'}
            />
          }
        >
          {props.trigger}
        </Show>
      </div>
      <Show when={open()}>
        <CloseContext.Provider value={() => setOpen(false)}>
          <div
            ref={menu}
            role="menu"
            class={cn(
              'absolute top-full z-20 mt-2 w-max min-w-max rounded-xl border border-border bg-popover p-1 shadow-lg',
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
  trailingIcon?: string;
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
        props.variant === 'destructive' && 'justify-between gap-3 text-destructive hover:bg-accent',
        props.variant !== 'destructive' && 'text-foreground hover:bg-accent',
        props.class,
      )}
      onClick={() => {
        close();
        props.onSelect();
      }}
    >
      <Show
        when={props.variant === 'destructive'}
        fallback={
          <>
            <Show when={props.icon}>
              <Icon name={props.icon!} class="size-4 shrink-0 text-muted-foreground" />
            </Show>
            <span class="whitespace-nowrap">{props.children}</span>
          </>
        }
      >
        <span class="whitespace-nowrap text-sm font-medium text-destructive">{props.children}</span>
        <div class="flex h-4 w-4 shrink-0 items-center justify-center">
          <Icon name={props.trailingIcon ?? 'ph:trash-simple-bold'} class="size-4 text-destructive" />
        </div>
      </Show>
    </button>
  );
}
