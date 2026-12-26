import { Show, createEffect, createSignal, onCleanup, onMount, type JSX } from 'solid-js';
import { Portal } from 'solid-js/web';
import { cn } from '../lib/cn';
import { useFloatingHelper } from '../lib/floating';

export interface FloatingTooltipProps {
  placement?: 'top' | 'bottom' | 'left' | 'right';
  offsetPx?: number;
  tooltipClass?: string;
  openDelayMs?: number;
  trigger: JSX.Element;
  children: JSX.Element;
}

/** Port of aimlapi-front kit/tooltips/FloatingTooltip.vue on @floating-ui/dom. */
export function FloatingTooltip(props: FloatingTooltipProps) {
  const [open, setOpen] = createSignal(false);
  const [positioned, setPositioned] = createSignal(false);
  const [coords, setCoords] = createSignal({ x: 0, y: 0 });
  let triggerRef: HTMLSpanElement | undefined;
  let panelRef: HTMLSpanElement | undefined;
  let timer: number | null = null;

  const floating = useFloatingHelper({
    placement: props.placement ?? 'top',
    offsetPx: props.offsetPx ?? 8,
    onPosition: (next) => {
      setCoords({ x: next.x, y: next.y });
      setPositioned(true);
    },
  });

  const clearTimer = () => {
    if (timer !== null) {
      window.clearTimeout(timer);
      timer = null;
    }
  };
  const scheduleOpen = () => {
    clearTimer();
    const ms = Math.max(0, Math.floor(Number(props.openDelayMs ?? 0) || 0));
    if (ms <= 0) setOpen(true);
    else {
      timer = window.setTimeout(() => {
        setOpen(true);
        timer = null;
      }, ms);
    }
  };
  const closeNow = () => {
    clearTimer();
    setOpen(false);
  };

  createEffect(() => {
    if (!open()) {
      setPositioned(false);
      floating.stop();
      return;
    }
    queueMicrotask(() => {
      if (triggerRef && panelRef) floating.start(triggerRef, panelRef);
    });
  });

  onMount(() => {
    const onScroll = () => closeNow();
    window.addEventListener('scroll', onScroll, true);
    onCleanup(() => {
      window.removeEventListener('scroll', onScroll, true);
      clearTimer();
      floating.stop();
    });
  });

  return (
    <span class="relative max-w-full">
      <span
        ref={triggerRef}
        class="block max-w-full"
        onMouseEnter={scheduleOpen}
        onMouseLeave={closeNow}
        onFocusIn={scheduleOpen}
        onFocusOut={closeNow}
        onTouchStart={() => setOpen(true)}
        onTouchEnd={closeNow}
      >
        {props.trigger}
      </span>
      <Show when={open()}>
        <Portal>
          <span
            ref={panelRef}
            class={cn('pointer-events-none fixed z-[9000] max-w-[270px]', props.tooltipClass)}
            aria-hidden={!positioned()}
            role="tooltip"
            data-positioned={positioned() ? 'true' : 'false'}
            style={{
              left: `${coords().x}px`,
              top: `${coords().y}px`,
              visibility: positioned() ? 'visible' : 'hidden',
            }}
          >
            <span class="block rounded-xl border border-border bg-background px-3 py-2 text-[12px] leading-snug font-medium text-foreground shadow-xl">
              {props.children}
            </span>
          </span>
        </Portal>
      </Show>
    </span>
  );
}
