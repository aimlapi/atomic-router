/** Pure chart helpers shared by the Chart component (kept in the kit so uikit stays isolated). */

export interface ChartSeries {
  key: string;
  label?: string;
  values: number[];
  color?: string;
}

const CHART_COLORS = [
  'hsl(var(--chart-1))',
  'hsl(var(--chart-2))',
  'hsl(var(--chart-3))',
  'hsl(var(--chart-4))',
  'hsl(var(--chart-5))',
  'hsl(var(--chart-6))',
  'hsl(var(--chart-others))',
];

export function chartColor(index: number): string {
  const size = CHART_COLORS.length;
  return CHART_COLORS[((Math.trunc(index) % size) + size) % size]!;
}

/** True when at least one bar has a positive value (the chart's empty-state guard). */
export function chartHasData(labels: readonly string[], series: readonly ChartSeries[]): boolean {
  if (labels.length === 0) return false;
  return series.some((entry) => entry.values.some((value) => Number(value) > 0));
}

function niceStep(raw: number, integer: boolean): number {
  if (!Number.isFinite(raw) || raw <= 0) return 1;
  if (integer) return Math.max(1, Math.ceil(raw));
  const pow = 10 ** Math.floor(Math.log10(raw));
  const frac = raw / pow;
  const nice = frac <= 1 ? 1 : frac <= 2 ? 2 : frac <= 5 ? 5 : 10;
  return nice * pow;
}

/**
 * Y-axis ticks from 0 to the first nice step >= maxValue.
 * `integer` keeps count axes whole (no "0.667"/"1.333" ticks) and `intervals` is the
 * minimum number of steps (3 → at least 4 ticks). Zero/negative input yields a [0..3] axis.
 */
export function chartTicks(maxValue: number, intervals = 3, integer = false): number[] {
  const max = Number.isFinite(maxValue) && maxValue > 0 ? maxValue : 1;
  const step = niceStep(max / Math.max(1, intervals), integer);
  const steps = Math.max(Math.max(1, intervals), Math.ceil(max / step));
  const ticks: number[] = [];
  for (let i = 0; i <= steps; i++) {
    const value = step * i;
    ticks.push(integer ? Math.round(value) : Number(value.toPrecision(12)));
  }
  return ticks;
}
