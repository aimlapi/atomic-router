import { For, Show } from 'solid-js';
import { cn } from '../../lib/cn';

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
  return (
    <div class={cn('relative border-b border-border', props.class)}>
      <div class="no-scrollbar relative -mx-4 flex gap-8 overflow-x-auto px-4">
        <For each={props.tabs}>
          {(tab) => {
            const active = () => props.value === tab.value;
            return (
              <button
                type="button"
                class={cn(
                  'relative z-10 shrink-0 whitespace-nowrap px-1 pb-3 text-sm font-medium transition-colors',
                  active() ? 'text-foreground' : 'text-muted-foreground hover:text-foreground',
                )}
                onClick={() => props.onChange(tab.value)}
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
