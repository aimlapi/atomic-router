import { For, Show, createMemo } from 'solid-js';
import { cn } from '../lib/cn';
import { formatShortNumber } from '../lib/format';
import { chartColor, chartHasData, chartTicks, type ChartSeries } from '../lib/chart';

export type { ChartSeries };
export { chartColor } from '../lib/chart';

/** Hand-rolled Solid SVG stacked bar chart using the --chart-1..6 / --chart-others tokens. */
export function Chart(props: {
  labels: string[];
  series: ChartSeries[];
  height?: number;
  /** Y-axis is a whole-number count (requests/errors/tokens) instead of a fractional scale. */
  integer?: boolean;
  valueFormat?: (value: number) => string;
  emptyText?: string;
  class?: string;
}) {
  const W = 720;
  const H = props.height ?? 240;
  const PAD = { left: 52, right: 12, top: 12, bottom: 34 };
  const plotW = W - PAD.left - PAD.right;
  const plotH = H - PAD.top - PAD.bottom;
  const fmt = (value: number) => (props.valueFormat ? props.valueFormat(value) : formatShortNumber(value));

  const totals = createMemo(() => {
    const n = props.labels.length;
    return Array.from({ length: n }, (_, i) =>
      props.series.reduce((sum, s) => sum + Math.max(0, Number(s.values[i] ?? 0) || 0), 0),
    );
  });
  const maxValue = createMemo(() => {
    const max = Math.max(0, ...totals());
    return max > 0 ? max : 1;
  });
  const ticks = createMemo(() => chartTicks(maxValue(), 3, Boolean(props.integer)));
  const axisMax = () => {
    const list = ticks();
    return list[list.length - 1] || 1;
  };
  const band = () => (props.labels.length > 0 ? plotW / props.labels.length : plotW);
  const barW = () => Math.max(2, Math.min(28, band() * 0.68));
  const labelStep = () => Math.max(1, Math.ceil(props.labels.length / 8));

  const hasData = () => chartHasData(props.labels, props.series);

  const y = (value: number) => PAD.top + plotH - (value / axisMax()) * plotH;

  return (
    <div class={cn('w-full', props.class)}>
      <Show
        when={hasData()}
        fallback={
          <div class="flex h-40 items-center justify-center text-sm text-muted-foreground">
            {props.emptyText ?? 'No data for this range.'}
          </div>
        }
      >
        <svg
          viewBox={`0 0 ${W} ${H}`}
          class="h-auto w-full"
          role="img"
          aria-label="Time series chart"
        >
          <For each={ticks()}>
            {(tick) => (
              <g>
                <line
                  x1={PAD.left}
                  x2={W - PAD.right}
                  y1={y(tick)}
                  y2={y(tick)}
                  stroke="hsl(var(--border))"
                  stroke-width="1"
                  stroke-dasharray={tick === 0 ? undefined : '3 3'}
                />
                <text x={PAD.left - 8} y={y(tick) + 4} text-anchor="end" font-size="10" fill="hsl(var(--muted-foreground))">
                  {fmt(tick)}
                </text>
              </g>
            )}
          </For>
          <For each={props.labels}>
            {(label, i) => (
              <Show when={i() % labelStep() === 0 || i() === props.labels.length - 1}>
                <text
                  x={PAD.left + band() * i() + band() / 2}
                  y={H - PAD.bottom + 18}
                  text-anchor="middle"
                  font-size="10"
                  fill="hsl(var(--muted-foreground))"
                >
                  {label}
                </text>
              </Show>
            )}
          </For>
          <For each={props.labels}>
            {(label, i) => {
              const x = () => PAD.left + band() * i() + (band() - barW()) / 2;
              let acc = 0;
              return (
                <g>
                  {props.series.map((series, si) => {
                    const value = Math.max(0, Number(series.values[i()] ?? 0) || 0);
                    const from = acc;
                    acc += value;
                    if (value <= 0) return null;
                    const top = y(acc);
                    const bottom = y(from);
                    const h = Math.max(1, bottom - top);
                    return (
                      <rect
                        x={x()}
                        y={top}
                        width={barW()}
                        height={h}
                        rx="2"
                        fill={series.color ?? chartColor(si)}
                      >
                        <title>{`${label} · ${series.label ?? series.key}: ${fmt(value)}`}</title>
                      </rect>
                    );
                  })}
                </g>
              );
            }}
          </For>
        </svg>
      </Show>
      <Show when={props.series.length > 1 && hasData()}>
        <div class="mt-2 flex flex-wrap gap-x-4 gap-y-1">
          <For each={props.series}>
            {(series, si) => (
              <div class="flex items-center gap-1.5 text-xs text-muted-foreground">
                <span
                  class="inline-block size-2.5 rounded-sm"
                  style={{ 'background-color': series.color ?? chartColor(si()) }}
                />
                <span class="truncate">{series.label ?? series.key}</span>
              </div>
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}
