import { describe, expect, it } from 'vitest';
import { chartColor, chartHasData, chartTicks } from '../uikit/lib/chart';

describe('chart helpers', () => {
  it('cycles the chart token colors and falls back to others', () => {
    expect(chartColor(0)).toBe('hsl(var(--chart-1))');
    expect(chartColor(5)).toBe('hsl(var(--chart-6))');
    expect(chartColor(6)).toBe('hsl(var(--chart-others))');
    expect(chartColor(7)).toBe('hsl(var(--chart-1))');
    expect(chartColor(13)).toBe('hsl(var(--chart-others))');
  });

  it('produces integer ticks for count axes (no fractional 0.667/1.333 ticks)', () => {
    for (const max of [1, 2, 3, 5, 7, 10, 150]) {
      const ticks = chartTicks(max, 3, true);
      expect(ticks.every((tick) => Number.isInteger(tick))).toBe(true);
      expect(ticks[0]).toBe(0);
      expect(ticks[ticks.length - 1]).toBeGreaterThanOrEqual(max);
      expect(ticks.length).toBeGreaterThanOrEqual(3);
    }
    expect(chartTicks(2, 3, true)).toEqual([0, 1, 2, 3]);
    expect(chartTicks(10, 3, false).some((tick) => !Number.isInteger(tick))).toBe(false);
  });

  it('keeps fractional ticks for cost/latency scales and guards zero/negative', () => {
    const cost = chartTicks(0.003, 3, false);
    expect(cost[0]).toBe(0);
    expect(cost[cost.length - 1]).toBeGreaterThanOrEqual(0.003);
    expect(cost.some((tick) => tick > 0 && tick < 1)).toBe(true);
    const latency = chartTicks(906, 3, false);
    expect(latency[latency.length - 1]).toBeGreaterThanOrEqual(906);
    expect(chartTicks(0, 3, true)).toEqual([0, 1, 2, 3]);
    expect(chartTicks(-5, 3, true)).toEqual([0, 1, 2, 3]);
  });

  it('detects data for the empty state', () => {
    expect(chartHasData([], [])).toBe(false);
    expect(chartHasData(['Dec 26'], [{ key: 'requests', values: [0] }])).toBe(false);
    expect(chartHasData(['Dec 26'], [{ key: 'requests', values: [0, 0] }])).toBe(false);
    expect(chartHasData(['Dec 25', 'Dec 26'], [{ key: 'requests', values: [1, 0] }])).toBe(true);
  });
});
