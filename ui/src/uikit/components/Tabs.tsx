import { For, Show, createEffect, createSignal, onCleanup, onMount } from 'solid-js';
import { cn } from '../lib/cn';

export interface Tab {
  label: string;
  value: string;
  count?: number;
}

export interface TabsProps {
  tabs: Tab[];
  value: string;
  onChange: (value: string) => void;
  class?: string;
  /** Prefix for the tab/tabpanel DOM ids (default `tabs`); panels use `tabDomId`. */
  idPrefix?: string;
  ariaLabel?: string;
}

/** DOM id shared by a tab button and its panel (`<prefix>-tab-<value>` / `-panel-<value>`). */
export function tabDomId(prefix: string, value: string, part: 'tab' | 'panel' = 'tab'): string {
  return `${prefix}-${part}-${value}`;
}

/** Port of aimlapi-front kit/tabs/Tabs.vue: underline tabs with sliding indicator + edge fades. */
export function Tabs(props: TabsProps) {
  let container: HTMLDivElement | undefined;
  const [indicator, setIndicator] = createSignal({ width: 0, left: 0 });
  const [showLeftFade, setShowLeftFade] = createSignal(false);
  const [showRightFade, setShowRightFade] = createSignal(false);

  const buttons = () => Array.from(container?.querySelectorAll<HTMLButtonElement>('button[role="tab"]') ?? []);

  const updateFades = () => {
    if (!container) return;
    const { scrollLeft, scrollWidth, clientWidth } = container;
    setShowLeftFade(scrollLeft > 0);
    setShowRightFade(scrollLeft < scrollWidth - clientWidth - 1);
  };

  const updateIndicator = () => {
    queueMicrotask(() => {
      if (!container) return;
      const index = props.tabs.findIndex((tab) => tab.value === props.value);
      const button = buttons()[index];
      if (!button) return;
      const containerRect = container.getBoundingClientRect();
      const buttonRect = button.getBoundingClientRect();
      setIndicator({
        width: buttonRect.width,
        left: buttonRect.left - containerRect.left + container.scrollLeft,
      });
      updateFades();
    });
  };

  const scrollToTab = (value: string) => {
    if (!container) return;
    const index = props.tabs.findIndex((tab) => tab.value === value);
    const button = buttons()[index];
    if (!button) return;
    const containerRect = container.getBoundingClientRect();
    const buttonRect = button.getBoundingClientRect();
    const target = buttonRect.left - containerRect.left + container.scrollLeft - containerRect.width / 2 + buttonRect.width / 2;
    container.scrollTo({ left: target, behavior: 'smooth' });
  };

  const select = (value: string) => {
    props.onChange(value);
    queueMicrotask(() => {
      scrollToTab(value);
      buttons()
        .find((button) => button.dataset.value === value)
        ?.focus();
    });
  };

  const move = (from: string, delta: number) => {
    const index = props.tabs.findIndex((tab) => tab.value === from);
    if (index < 0 || props.tabs.length === 0) return;
    const next = props.tabs[(index + delta + props.tabs.length) % props.tabs.length];
    if (next) select(next.value);
  };

  createEffect(() => {
    props.value;
    props.tabs.length;
    updateIndicator();
  });

  onMount(() => {
    const onResize = () => {
      updateIndicator();
      updateFades();
    };
    window.addEventListener('resize', onResize);
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(() => updateIndicator()) : null;
    if (container) observer?.observe(container);
    const timer = window.setTimeout(() => {
      updateIndicator();
      updateFades();
    }, 50);
    onCleanup(() => {
      window.removeEventListener('resize', onResize);
      observer?.disconnect();
      window.clearTimeout(timer);
    });
  });

  return (
    <div class={cn('relative border-b border-border', props.class)}>
      <Show when={showLeftFade()}>
        <div class="pointer-events-none absolute -top-1 -left-4 bottom-0 z-20 w-12 bg-linear-to-r from-background via-background/80 to-transparent" />
      </Show>
      <Show when={showRightFade()}>
        <div class="pointer-events-none absolute -top-1 -right-4 bottom-0 z-20 w-12 bg-linear-to-l from-background via-background/80 to-transparent" />
      </Show>
      <div
        ref={container}
        role="tablist"
        aria-label={props.ariaLabel}
        class="no-scrollbar relative -mx-4 flex gap-8 overflow-x-auto px-4"
        onScroll={() => updateFades()}
      >
        <For each={props.tabs}>
          {(tab) => {
            const active = () => props.value === tab.value;
            return (
              <button
                type="button"
                role="tab"
                id={tabDomId(props.idPrefix ?? 'tabs', tab.value, 'tab')}
                aria-controls={tabDomId(props.idPrefix ?? 'tabs', tab.value, 'panel')}
                aria-selected={active()}
                tabIndex={active() ? 0 : -1}
                data-value={tab.value}
                class={cn(
                  'relative z-10 shrink-0 rounded-sm px-1 pb-3 text-sm font-medium whitespace-nowrap transition-colors',
                  active() ? 'text-foreground' : 'text-muted-foreground hover:text-foreground',
                )}
                onClick={() => props.onChange(tab.value)}
                onKeyDown={(event) => {
                  if (event.key === 'ArrowRight') {
                    event.preventDefault();
                    move(tab.value, 1);
                  } else if (event.key === 'ArrowLeft') {
                    event.preventDefault();
                    move(tab.value, -1);
                  } else if (event.key === 'Home' && props.tabs[0]) {
                    event.preventDefault();
                    select(props.tabs[0].value);
                  } else if (event.key === 'End' && props.tabs.length > 0) {
                    event.preventDefault();
                    select(props.tabs[props.tabs.length - 1]!.value);
                  }
                }}
              >
                {tab.label}
                <Show when={tab.count !== undefined}>
                  <span class="ml-1.5 text-xs text-muted-foreground">{tab.count}</span>
                </Show>
              </button>
            );
          }}
        </For>
        <span
          class="absolute bottom-0 z-10 h-0.5 bg-foreground transition-all duration-300 ease-in-out"
          style={{ width: `${indicator().width}px`, left: `${indicator().left}px` }}
        />
      </div>
    </div>
  );
}
