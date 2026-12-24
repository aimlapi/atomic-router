import { For } from 'solid-js';
import { Badge } from './ui/Badge';

/** Declared dependency ids as installed (green) / missing (amber) badges (D148). */
export function DependencyBadges(props: { dependencies: string[]; missing: string[]; class?: string }) {
  return (
    <div class={`flex flex-wrap gap-1 ${props.class ?? ''}`}>
      <For each={props.dependencies}>
        {(dependency) => {
          const missing = () => props.missing.includes(dependency);
          return (
            <span title={missing() ? `${dependency} — missing` : `${dependency} — installed`}>
              <Badge color={missing() ? 'amber' : 'green'} class="max-w-[260px] truncate px-2 font-mono text-[11px]">
                {dependency}
              </Badge>
            </span>
          );
        }}
      </For>
    </div>
  );
}
