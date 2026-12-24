import type { JSX } from 'solid-js';

export function PageHeader(props: {
  title: string;
  description?: JSX.Element;
  actions?: JSX.Element;
  eyebrow?: JSX.Element;
}) {
  return (
    <div class="mb-6 flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
      <div class="min-w-0">
        {props.eyebrow}
        <h1 class="text-2xl font-bold tracking-tight text-foreground">{props.title}</h1>
        {props.description ? (
          <div class="mt-1 text-sm text-muted-foreground">{props.description}</div>
        ) : null}
      </div>
      {props.actions ? <div class="flex flex-wrap items-center gap-2">{props.actions}</div> : null}
    </div>
  );
}
