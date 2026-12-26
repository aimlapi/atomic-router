import { A } from '@solidjs/router';
import { Show, splitProps, type JSX } from 'solid-js';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from '../lib/cn';
import { Spinner } from './Spinner';

export type ButtonRound = 'default' | 'lg' | 'xl' | 'full';

/** Matches @theme radius tokens in main.css — applied via style on Button. */
export const buttonRoundStyle: Record<ButtonRound, { 'border-radius': string }> = {
  default: { 'border-radius': 'calc(0.5rem - 2px)' },
  lg: { 'border-radius': '0.5rem' },
  xl: { 'border-radius': '12px' },
  full: { 'border-radius': '9999px' },
};

// Ported verbatim from aimlapi-front app/components/ui/button-variants.ts.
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
        surveyOutline:
          'border border-border bg-card text-foreground hover:border-muted-foreground/50 hover:bg-accent hover:text-accent-foreground active:border-muted-foreground/50 active:bg-accent active:text-accent-foreground',
      },
      size: {
        default: 'h-10 px-4 py-2 font-semibold',
        md: 'h-[42px] min-h-[42px] px-4 text-sm font-semibold',
        sm: 'h-9 px-3',
        survey: 'h-[42px] min-h-[42px] px-4 text-sm font-semibold',
        lg: 'h-11 px-8 font-semibold',
        topup: 'h-8 min-h-8 px-2 text-sm font-medium sm:h-9 sm:min-h-9 sm:px-3',
        auth: 'h-11 min-h-11 w-full px-4 text-sm font-semibold',
        xs: 'h-7 px-2 py-1 text-xs font-semibold',
        icon: 'h-10 w-10',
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
export type ButtonSize = NonNullable<ButtonVariants['size']>;

export interface ButtonProps extends Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, 'type'> {
  variant?: ButtonVariants['variant'];
  size?: ButtonSize;
  btnRound?: ButtonRound;
  loading?: boolean;
  type?: 'button' | 'submit' | 'reset';
  to?: string;
  href?: string;
  target?: string;
  rel?: string;
}

/** Port of aimlapi-front ui/Button.vue (full variants/sizes/btnRound recipe). */
export function Button(props: ButtonProps) {
  const [local, rest] = splitProps(props, [
    'variant',
    'size',
    'btnRound',
    'loading',
    'class',
    'children',
    'disabled',
    'type',
    'to',
    'href',
    'target',
    'rel',
    'style',
    'onClick',
  ]);
  const classes = () =>
    cn(
      buttonVariants({ variant: local.variant, size: local.size }),
      local.class,
      (local.to || local.href) && local.disabled && 'pointer-events-none opacity-50',
    );
  const roundStyle = () => {
    if (local.variant === 'link' || local.size === 'inline') return {};
    return buttonRoundStyle[local.btnRound ?? 'default'];
  };
  const style = () => ({ ...roundStyle(), ...(local.style as JSX.CSSProperties | undefined) });
  const content = () => (
    <>
      <Show when={local.loading}>
        <Spinner class="size-4" />
      </Show>
      {local.children}
    </>
  );

  if (local.to) {
    return (
      <A
        href={local.to!}
        tabindex={local.disabled ? -1 : undefined}
        aria-disabled={local.disabled ? true : undefined}
        class={classes()}
        style={style()}
        onClick={local.onClick as unknown as JSX.EventHandlerUnion<HTMLAnchorElement, MouseEvent>}
      >
        {content()}
      </A>
    );
  }
  if (local.href) {
    return (
      <a
        href={local.href}
        target={local.target}
        rel={local.rel}
        tabindex={local.disabled ? -1 : undefined}
        aria-disabled={local.disabled ? true : undefined}
        class={classes()}
        style={style()}
        onClick={local.onClick as unknown as JSX.EventHandlerUnion<HTMLAnchorElement, MouseEvent>}
      >
        {content()}
      </a>
    );
  }
  return (
    <button
      type={local.type ?? 'button'}
      disabled={local.disabled || local.loading}
      class={classes()}
      style={style()}
      onClick={local.onClick}
      {...rest}
    >
      {content()}
    </button>
  );
}
