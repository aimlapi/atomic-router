import type { JSX } from 'solid-js';
import { splitProps } from 'solid-js';
import { cn } from '../../lib/cn';

export function Table(props: JSX.HTMLAttributes<HTMLTableElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <div class={cn('w-full overflow-x-auto rounded-xl border border-border bg-card', local.class)}>
      <table class="w-full text-sm" {...rest}>
        {local.children}
      </table>
    </div>
  );
}

export function THead(props: JSX.HTMLAttributes<HTMLTableSectionElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <thead
      class={cn('bg-muted/40 text-xs uppercase tracking-wide text-muted-foreground', local.class)}
      {...rest}
    >
      {local.children}
    </thead>
  );
}

export function TBody(props: JSX.HTMLAttributes<HTMLTableSectionElement>) {
  return <tbody {...props} />;
}

export function TR(props: JSX.HTMLAttributes<HTMLTableRowElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <tr class={cn('border-t border-border transition-colors hover:bg-muted/40', local.class)} {...rest}>
      {local.children}
    </tr>
  );
}

export function TH(props: JSX.ThHTMLAttributes<HTMLTableCellElement>) {
  const [local, rest] = splitProps(props, ['class', 'children', 'scope']);
  return (
    <th
      scope={local.scope ?? 'col'}
      class={cn('px-4 py-2.5 text-left font-semibold whitespace-nowrap', local.class)}
      {...rest}
    >
      {local.children}
    </th>
  );
}

export function TD(props: JSX.TdHTMLAttributes<HTMLTableCellElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <td class={cn('px-4 py-3 align-middle', local.class)} {...rest}>
      {local.children}
    </td>
  );
}
