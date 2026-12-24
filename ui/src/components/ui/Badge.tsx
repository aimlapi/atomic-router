import { cva, type VariantProps } from 'class-variance-authority';
import type { JSX } from 'solid-js';
import { cn } from '../../lib/cn';

// Ported from aimlapi-front app/components/kit/badges/Badge.vue (same shape/palette).
const badgeVariants = cva('w-fit rounded-full px-3 py-0.5 text-center text-xs font-semibold', {
  variants: {
    color: {
      gray: 'bg-muted text-muted-foreground',
      blue: 'bg-primary/10 text-primary',
      green: 'bg-success/10 text-success',
      'dark-blue': 'bg-primary text-primary-foreground',
      brand: 'bg-brand/10 text-brand',
      amber: 'bg-warning/15 text-warning',
      red: 'bg-danger/10 text-danger',
    },
  },
  defaultVariants: {
    color: 'gray',
  },
});

export type BadgeColor = NonNullable<VariantProps<typeof badgeVariants>['color']>;

export function Badge(props: { color?: BadgeColor; class?: string; children: JSX.Element }) {
  return <span class={cn(badgeVariants({ color: props.color }), props.class)}>{props.children}</span>;
}
