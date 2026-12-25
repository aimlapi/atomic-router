import { cva, type VariantProps } from 'class-variance-authority';

/** Shared keyboard focus ring for interactive elements outside the Button recipe. */
export const focusRing =
  'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/45 focus-visible:ring-offset-1 focus-visible:ring-offset-background';

// Ported from aimlapi-front app/components/ui/button-variants.ts (same look and feel).
export const buttonVariants = cva(
  'inline-flex select-none touch-manipulation items-center justify-center gap-2 whitespace-nowrap text-sm font-medium transition-[scale,opacity] duration-150 ease-out active:scale-[0.97] motion-reduce:transition-none motion-reduce:active:scale-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/45 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:size-4 [&_svg]:shrink-0',
  {
    variants: {
      variant: {
        default: 'bg-foreground text-background hover:bg-foreground/90 active:bg-foreground/90',
        destructive: 'bg-destructive text-destructive-foreground hover:bg-destructive/90 active:bg-destructive/90',
        outline:
          'border border-border bg-card text-foreground hover:bg-accent hover:text-accent-foreground active:bg-accent active:text-accent-foreground',
        secondary:
          'bg-muted text-foreground hover:bg-accent hover:text-accent-foreground active:bg-accent active:text-accent-foreground',
        ghost: 'hover:bg-accent hover:text-accent-foreground active:bg-accent active:text-accent-foreground',
        link: 'text-brand underline-offset-4 hover:text-brand/90 hover:underline active:text-brand/90 active:underline focus-visible:rounded-sm',
        danger:
          'border border-destructive/30 bg-card text-destructive hover:bg-destructive/10 active:bg-destructive/15',
      },
      size: {
        default: 'h-10 px-4 py-2 font-semibold',
        md: 'h-[42px] min-h-[42px] px-4 text-sm font-semibold',
        sm: 'h-9 px-3',
        xs: 'h-7 px-2 py-1 text-xs font-semibold',
        lg: 'h-11 px-8 font-semibold',
        auth: 'h-11 min-h-11 w-full px-4 text-sm font-semibold',
        icon: 'h-9 w-9',
        inline: 'h-auto min-h-0 p-0 text-sm font-medium',
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'default',
    },
  },
);

export type ButtonVariants = VariantProps<typeof buttonVariants>;
