import {
  Show,
  createContext,
  createEffect,
  createSignal,
  createUniqueId,
  onCleanup,
  splitProps,
  useContext,
  type JSX,
} from 'solid-js';
import { Portal } from 'solid-js/web';
import { cn } from '../lib/cn';
import { useFloatingHelper } from '../lib/floating';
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

/** Port of aimlapi-front ui/DropdownMenu.vue: trigger button + menu panel. The panel is
 * portaled to `document.body` and positioned `fixed` with Floating UI (flip/shift/size/hide)
 * so a scroll/overflow container or stacking context can never clip it (D276). */
export function DropdownMenu(props: DropdownMenuProps) {
  const menuId = createUniqueId();
  const [open, setOpen] = createSignal(false);
  const [positioned, setPositioned] = createSignal(false);
  const [coords, setCoords] = createSignal({ x: 0, y: 0, maxHeight: 0, escaped: false });
  let root: HTMLDivElement | undefined;
  let triggerHost: HTMLDivElement | undefined;
  let menu: HTMLDivElement | undefined;
  let pendingFocus: 'first' | 'last' = 'first';

  const trigger = () => (triggerHost?.firstElementChild as HTMLElement | null) ?? null;
  const items = () => Array.from(menu?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? []);
  const focusItem = (index: number) => {
    const list = items();
    if (list.length === 0) return;
    list[(index + list.length) % list.length]?.focus();
  };

  const floating = useFloatingHelper({
    placement: props.align === 'left' ? 'bottom-start' : 'bottom-end',
    fallbackPlacements:
      props.align === 'left' ? ['top-start', 'bottom-end', 'top-end'] : ['top-end', 'bottom-start', 'top-start'],
    offsetPx: 8,
    maxHeight: true,
    hideWhenDetached: true,
    onPosition: (next) => {
      setCoords({
        x: next.x,
        y: next.y,
        maxHeight: next.availableHeight ?? 0,
        escaped: Boolean(next.escaped),
      });
      setPositioned(true);
    },
  });

  createEffect(() => {
    const el = trigger();
    if (!el) return;
    el.setAttribute('aria-haspopup', 'menu');
    el.setAttribute('aria-expanded', String(open()));
    el.setAttribute('aria-controls', menuId);
  });

  createEffect(() => {
    if (!open()) {
      setPositioned(false);
      floating.stop();
      return;
    }
    queueMicrotask(() => {
      const el = trigger();
      if (el && menu) floating.start(el, menu);
      pendingFocus === 'last' ? focusItem(items().length - 1) : focusItem(0);
    });
    const onPointer = (event: PointerEvent | MouseEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      if (root?.contains(target) || menu?.contains(target)) return;
      setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        setOpen(false);
        trigger()?.focus();
        return;
      }
      if (event.key === 'Tab') {
        setOpen(false);
        return;
      }
      if (!menu?.contains(document.activeElement) && document.activeElement !== trigger()) return;
      const list = items();
      const current = list.indexOf(document.activeElement as HTMLElement);
      if (event.key === 'ArrowDown') {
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
    document.addEventListener('pointerdown', onPointer, true);
    document.addEventListener('mousedown', onPointer, true);
    document.addEventListener('keydown', onKey);
    onCleanup(() => {
      document.removeEventListener('pointerdown', onPointer, true);
      document.removeEventListener('mousedown', onPointer, true);
      document.removeEventListener('keydown', onKey);
      floating.stop();
    });
  });

  const selectClose = () => {
    setOpen(false);
    // APG: activation returns focus to the trigger unless it moved somewhere else.
    queueMicrotask(() => {
      const active = document.activeElement;
      if (!active || active === document.body || menu?.contains(active)) trigger()?.focus();
    });
  };

  const openWithFocus = (which: 'first' | 'last') => {
    pendingFocus = which;
    setOpen(true);
  };

  return (
    <div ref={root} class={cn('relative shrink-0', props.rootClass)}>
      <div
        ref={triggerHost}
        class="contents"
        onClick={() => {
          pendingFocus = 'first';
          setOpen((value) => !value);
        }}
        onKeyDown={(event) => {
          if (!open() && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
            event.preventDefault();
            openWithFocus(event.key === 'ArrowUp' ? 'last' : 'first');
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
        <CloseContext.Provider value={selectClose}>
          <Portal>
            <div
              ref={menu}
              id={menuId}
              role="menu"
              class={cn(
                'fixed top-0 left-0 z-[10100] w-max min-w-max max-w-[min(320px,calc(100vw-16px))] overflow-y-auto rounded-xl border border-border bg-popover p-1 shadow-lg',
                props.panelClass,
              )}
              style={{
                position: 'fixed',
                left: `${coords().x}px`,
                top: `${coords().y}px`,
                'max-height': coords().maxHeight > 0 ? `${coords().maxHeight}px` : 'calc(100vh - 16px)',
                visibility: positioned() ? 'visible' : 'hidden',
              }}
              data-positioned={positioned() ? 'true' : 'false'}
              data-escaped={coords().escaped ? 'true' : 'false'}
            >
              {props.children}
            </div>
          </Portal>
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
