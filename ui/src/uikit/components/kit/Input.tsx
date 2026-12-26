import { Show, createEffect, createSignal, type JSX } from 'solid-js';
import { tv, type VariantProps } from 'tailwind-variants';
import { cn } from '../../lib/cn';

// Ported from aimlapi-front kit/inputs/Input.vue (contained/outlined, sm/md/auth).
const styles = tv({
  slots: {
    container: 'focus-auto relative flex w-full content-center overflow-hidden rounded-lg bg-muted',
    input: 'h-full flex-1 bg-transparent font-medium outline-hidden first:pl-2 last:pr-2',
    appendix: 'flex items-center font-medium',
    error: 'absolute top-[calc(100%+2px)] text-xs font-medium text-destructive',
    info: 'absolute top-[calc(100%+2px)] text-xs font-medium text-muted-foreground',
  },
  variants: {
    color: {
      contained: { container: 'bg-muted' },
      outlined: {
        container:
          'border border-border bg-card transition-colors transition-shadow duration-150 ease-out hover:border-border focus-within:ring-2 focus-within:ring-focus-ring/40 focus-within:ring-offset-1 focus-within:ring-offset-background',
      },
    },
    size: {
      sm: {
        container: 'h-8 min-h-8',
        input: 'touch-manipulation py-1.5 text-base leading-snug font-normal md:text-[13px]',
      },
      md: {
        input: 'touch-manipulation py-3 text-base leading-snug md:text-[13px]',
      },
      auth: {
        container: 'h-11 min-h-11 rounded-xl',
        input:
          'px-3 py-2 text-sm leading-snug font-normal first:pl-3 last:pr-3 placeholder:text-sm placeholder:font-normal placeholder:text-muted-foreground',
      },
    },
    error: {
      true: {
        container:
          'border-destructive! hover:border-destructive! focus-within:ring-2 focus-within:ring-destructive/35 focus-within:ring-offset-1 focus-within:ring-offset-background!',
      },
    },
    infoPosition: {
      left: { info: 'left-0', error: 'left-0' },
      right: { info: 'right-0', error: 'right-0' },
      center: { info: 'left-0 right-0', error: 'left-0 right-0' },
    },
  },
  compoundVariants: [
    {
      color: 'outlined',
      size: 'auth',
      class: {
        container:
          'rounded-xl outline-none! focus-within:shadow-none focus-within:ring-0 focus-visible:outline-none!',
        input: 'outline-none focus:outline-none focus-visible:outline-none',
        appendix:
          '[&_button]:outline-none [&_button]:focus:outline-none [&_button]:focus-visible:outline-none',
      },
    },
    {
      color: 'outlined',
      size: 'auth',
      error: true,
      class: { container: 'focus-within:shadow-none! focus-within:ring-0!' },
    },
  ],
  defaultVariants: { size: 'md', color: 'contained', infoPosition: 'right' },
});

type Theme = VariantProps<typeof styles>;

export interface KitInputProps {
  value: string | number | null;
  onValueChange?: (value: string | number) => void;
  color?: Theme['color'];
  size?: Theme['size'];
  infoPosition?: Theme['infoPosition'];
  state?: 'error' | 'default';
  instant?: boolean;
  as?: 'input' | 'textarea';
  format?: (value: string | number | null) => string | number;
  id?: string;
  name?: string;
  autocomplete?: string;
  type?: JSX.InputHTMLAttributes<HTMLInputElement>['type'];
  placeholder?: string;
  disabled?: boolean;
  class?: string;
  inputClass?: string;
  prefix?: JSX.Element;
  suffix?: JSX.Element;
  errorText?: JSX.Element;
  info?: JSX.Element;
  ariaLabel?: string;
  autofocus?: boolean;
  min?: number | string;
  max?: number | string;
  step?: number | string;
  inputmode?: JSX.InputHTMLAttributes<HTMLInputElement>['inputmode'];
  onBlur?: () => void;
  onKeyDown?: JSX.EventHandler<HTMLInputElement | HTMLTextAreaElement, KeyboardEvent>;
}

/** Port of aimlapi-front kit/inputs/Input.vue: adorned input with committed value. */
export function KitInput(props: KitInputProps) {
  const fmt = (value: string | number | null) => (props.format ? props.format(value) : value);
  const initial = () => {
    const formatted = fmt(props.value);
    return formatted === null || formatted === undefined ? '' : String(formatted);
  };
  const [text, setText] = createSignal(initial());

  createEffect(() => {
    setText(initial());
  });

  const theme = () =>
    styles({
      color: props.color,
      size: props.size,
      infoPosition: props.infoPosition,
      error: !!props.errorText || props.state === 'error',
    });
  const parsed = (raw: string) => (typeof props.value === 'number' ? Number(raw) : raw);
  const commit = (raw: string) => {
    props.onValueChange?.(parsed(raw));
  };
  const onInput = (raw: string) => {
    setText(raw);
    if (props.instant) commit(raw);
  };

  return (
    <div
      class={cn(
        props.color === 'outlined' ? 'autofill-surface-card' : 'autofill-surface-muted',
        theme().container(),
        props.class,
      )}
    >
      <Show when={props.prefix}>
        <div class={theme().appendix()}>{props.prefix}</div>
      </Show>
      <Show
        when={props.as === 'textarea'}
        fallback={
          <input
            id={props.id}
            name={props.name}
            autocomplete={props.autocomplete}
            type={props.type ?? 'text'}
            class={cn(theme().input(), props.inputClass)}
            value={text()}
            placeholder={props.placeholder}
            disabled={props.disabled}
            aria-label={props.ariaLabel}
            autofocus={props.autofocus}
            min={props.min}
            max={props.max}
            step={props.step}
            inputmode={props.inputmode}
            onInput={(event) => onInput(event.currentTarget.value)}
            onChange={(event) => onInput(event.currentTarget.value)}
            onBlur={() => {
              commit(text());
              props.onBlur?.();
            }}
            onKeyDown={props.onKeyDown}
          />
        }
      >
        <textarea
          id={props.id}
          name={props.name}
          class={cn(theme().input(), props.inputClass)}
          value={text()}
          placeholder={props.placeholder}
          disabled={props.disabled}
          aria-label={props.ariaLabel}
          onInput={(event) => onInput(event.currentTarget.value)}
          onBlur={() => {
            commit(text());
            props.onBlur?.();
          }}
          onKeyDown={props.onKeyDown}
        />
      </Show>
      <Show when={props.errorText}>
        <div class={theme().error()}>{props.errorText}</div>
      </Show>
      <Show when={!props.errorText && props.info}>
        <div class={theme().info()}>{props.info}</div>
      </Show>
      <Show when={props.suffix}>
        <div class={theme().appendix()}>{props.suffix}</div>
      </Show>
    </div>
  );
}
