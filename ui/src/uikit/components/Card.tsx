import { splitProps, type JSX } from 'solid-js';
import { cn } from '../lib/cn';

/** Card composition using aimlapi's kit tile chrome (CabinetMetricCard / BaseCard tokens). */
export function Card(props: JSX.HTMLAttributes<HTMLDivElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <div class={cn('rounded-xl border border-border bg-card text-card-foreground', local.class)} {...rest}>
      {local.children}
    </div>
  );
}

export function CardHeader(props: JSX.HTMLAttributes<HTMLDivElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <div class={cn('flex flex-col gap-1.5 p-5', local.class)} {...rest}>
      {local.children}
    </div>
  );
}

export function CardTitle(props: JSX.HTMLAttributes<HTMLHeadingElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <h3 class={cn('text-base leading-none font-semibold tracking-tight', local.class)} {...rest}>
      {local.children}
    </h3>
  );
}

export function CardDescription(props: JSX.HTMLAttributes<HTMLParagraphElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <p class={cn('text-sm text-muted-foreground', local.class)} {...rest}>
      {local.children}
    </p>
  );
}

export function CardContent(props: JSX.HTMLAttributes<HTMLDivElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <div class={cn('p-5 pt-0', local.class)} {...rest}>
      {local.children}
    </div>
  );
}
