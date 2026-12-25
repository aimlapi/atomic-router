import { For, Show } from 'solid-js';
import { cn } from '../../lib/cn';
import { focusRing } from './button-variants';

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
}

/** Port of aimlapi-front kit/tabs/Tabs: underline tabs under a border-b. */
export function Tabs(props: TabsProps) {
  let list: HTMLDivElement | undefined;

  const select = (value: string) => {
    props.onChange(value);
    queueMicrotask(() => {
      const buttons = Array.from(list?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? []);
      buttons.find((button) => button.dataset.value === value)?.focus();
    });
  };
  const move = (from: string, delta: number) => {
    const index = props.tabs.findIndex((tab) => tab.value === from);
    if (index < 0 || props.tabs.length === 0) return;
    const next = props.tabs[(index + delta + props.tabs.length) % props.tabs.length];
    if (next) select(next.value);
  };

  return (
    <div class={cn('relative border-b border-border', props.class)}>
      <div
        ref={list}
        role="tablist"
        class="no-scrollbar relative -mx-4 flex gap-8 overflow-x-auto px-4"
      >
        <For each={props.tabs}>
          {(tab) => {
            const active = () => props.value === tab.value;
            return (
              <button
                type="button"
                role="tab"
                aria-selected={active()}
                tabIndex={active() ? 0 : -1}
                data-value={tab.value}
                class={cn(
                  'relative z-10 shrink-0 rounded-sm whitespace-nowrap px-1 pb-3 text-sm font-medium transition-colors',
                  active() ? 'text-foreground' : 'text-muted-foreground hover:text-foreground',
                  focusRing,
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
                <Show when={active()}>
                  <span class="absolute inset-x-0 bottom-0 h-0.5 bg-foreground" />
                </Show>
              </button>
            );
          }}
        </For>
      </div>
    </div>
  );
}
