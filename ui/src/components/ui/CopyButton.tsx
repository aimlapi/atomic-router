import { createSignal } from 'solid-js';
import { cn } from '../../lib/cn';
import { focusRing } from './button-variants';
import { Icon } from './Icon';

export function CopyButton(props: { value: string; class?: string; label?: string }) {
  const [copied, setCopied] = createSignal(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(props.value);
    } catch {
      const area = document.createElement('textarea');
      area.value = props.value;
      document.body.appendChild(area);
      area.select();
      document.execCommand('copy');
      area.remove();
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1400);
  };
  return (
    <button
      type="button"
      onClick={copy}
      aria-label={props.label ?? 'Copy'}
      title={props.label ?? 'Copy'}
      class={cn(
        'inline-flex size-7 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground',
        focusRing,
        props.class,
      )}
    >
      <Icon name={copied() ? 'check' : 'copy'} class={cn('size-4', copied() && 'text-success')} />
    </button>
  );
}
