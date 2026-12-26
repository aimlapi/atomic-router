import type { JSX } from 'solid-js';
import { tv, type VariantProps } from 'tailwind-variants';

// Ported from aimlapi-front kit/badges/Badge.vue (tv recipe + gradients). App callers also
// use the token-palette aliases brand/amber/red (documented departure: no new tokens).
const badgeTheme = tv({
  base: 'font-semibold text-xs rounded-full text-center py-0.5 px-3 w-fit',
  variants: {
    color: {
      gray: 'bg-muted text-muted-foreground',
      blue: 'bg-primary/10 text-primary',
      green: 'bg-success/10 text-success',
      'dark-blue': 'text-primary-foreground bg-primary',
      free: 'text-white',
      promo: 'text-white',
      brand: 'bg-brand/10 text-brand',
      amber: 'bg-warning/15 text-warning',
      red: 'bg-danger/10 text-danger',
    },
  },
  defaultVariants: {
    color: 'gray',
  },
});

export type BadgeColor = NonNullable<VariantProps<typeof badgeTheme>['color']>;

export function Badge(props: { color?: BadgeColor; class?: string; title?: string; children: JSX.Element }) {
  const gradientStyle = () => {
    if (props.color === 'free') {
      return {
        background: 'linear-gradient(245.77deg, #4ADE80 0%, #22D3EE 33%, #3B82F6 67%, #8B5CF6 100%)',
      };
    }
    if (props.color === 'promo') {
      return {
        'background-image':
          'linear-gradient(135deg, rgba(255,255,255,0.22) 0%, rgba(255,255,255,0) 35%), linear-gradient(135deg, #FB923C 0%, #F43F5E 40%, #A855F7 100%)',
        'background-size': '260% 260%',
        'background-position': '0% 50%',
        'will-change': 'background-position',
        animation: 'badge-promo-shimmer 2.4s ease-in-out infinite',
      };
    }
    return {};
  };
  return (
    <span class={badgeTheme({ color: props.color ?? 'gray' })} style={gradientStyle()} title={props.title}>
      {props.children}
    </span>
  );
}
