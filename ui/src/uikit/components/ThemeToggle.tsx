import { Show, onMount, createSignal } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';
import { theme, toggleTheme } from '../lib/theme';

/** Port of aimlapi-front layouts/theme/ThemeToggle.vue. */
export function ThemeToggle(props: { iconOnly?: boolean; class?: string }) {
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));
  const showDark = () => mounted() && theme() === 'dark';
  return (
    <button
      type="button"
      class={cn(
        'flex w-full items-center rounded-md text-[13px] text-muted-foreground transition-colors outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background',
        props.iconOnly ? 'justify-center px-2 py-[7px]' : 'gap-2.5 px-2.5 py-[7px]',
        props.class,
      )}
      title={showDark() ? 'Switch to light theme' : 'Switch to dark theme'}
      aria-label={showDark() ? 'Switch to light theme' : 'Switch to dark theme'}
      onClick={toggleTheme}
    >
      <Icon name={showDark() ? 'lucide:sun' : 'lucide:moon'} class="h-4 w-4 shrink-0" />
      <Show when={!props.iconOnly}>
        <span class="text-[13px] leading-snug">{showDark() ? 'Light mode' : 'Dark mode'}</span>
      </Show>
    </button>
  );
}
