import { splitProps, type JSX } from 'solid-js';
import { cn } from '../lib/cn';

/** Kit BaseTable parts (THead/TBody/TR/TH/TD) for hand-built tables. */
export function Table(props: JSX.HTMLAttributes<HTMLTableElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <div class={cn('w-full overflow-x-auto', local.class)}>
      <table class="min-w-full text-sm" {...rest}>
        {local.children}
      </table>
    </div>
  );
}

export function THead(props: JSX.HTMLAttributes<HTMLTableSectionElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <thead class={cn('border-b border-border/50', local.class)} {...rest}>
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
    <tr class={cn('transition-colors duration-300 hover:bg-muted/50', local.class)} {...rest}>
      {local.children}
    </tr>
  );
}

export function TH(props: JSX.ThHTMLAttributes<HTMLTableCellElement>) {
  const [local, rest] = splitProps(props, ['class', 'children', 'scope']);
  return (
    <th
      scope={local.scope ?? 'col'}
      class={cn(
        'bg-transparent px-5 py-4 text-left text-xs font-semibold tracking-wider whitespace-nowrap text-muted-foreground uppercase',
        local.class,
      )}
      {...rest}
    >
      {local.children}
    </th>
  );
}

export function TD(props: JSX.TdHTMLAttributes<HTMLTableCellElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <td class={cn('p-4 text-sm whitespace-nowrap', local.class)} {...rest}>
      {local.children}
    </td>
  );
}
