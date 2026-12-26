import { A } from '@solidjs/router';
import type { JSX } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

/** Port of aimlapi-front layouts/sidebar/SidebarLink.vue (13px links, active invert). */
export function SidebarLink(props: {
  href: string;
  icon?: string;
  emoji?: string;
  label?: string;
  active?: boolean;
  gap?: string;
  class?: string;
  onClick?: () => void;
  children?: JSX.Element;
}) {
  return (
    <A
      href={props.href}
      end={props.href === '/'}
      onClick={() => props.onClick?.()}
      title={props.label}
      aria-label={props.label}
      style={props.gap ? { gap: `${props.gap}px` } : undefined}
      class={cn(
        'flex items-center gap-2.5 rounded-md px-2.5 py-[7px] text-[13px] leading-snug transition-colors select-none outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background',
        props.active
          ? 'bg-foreground font-medium text-background hover:bg-foreground/90'
          : 'text-muted-foreground hover:bg-sidebar-accent hover:text-sidebar-accent-foreground',
        props.class,
      )}
    >
      {props.emoji ? (
        <span class="text-base leading-none grayscale">{props.emoji}</span>
      ) : props.icon ? (
        <Icon name={props.icon} class="h-4! w-4! shrink-0" />
      ) : null}
      <span class="truncate">{props.children}</span>
    </A>
  );
}
