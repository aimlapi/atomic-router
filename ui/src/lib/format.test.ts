import { describe, expect, it } from 'vitest';
import { formatCount, formatTokens } from './format';
import { isKeySetting } from './settings';
import {
  formatLocalTimestamp,
  formatUtcInstant,
  formatUtcOffset,
  formatUtcRange,
  formatUtcTimestamp,
  localZoneLabel,
} from './time';

describe('formatCount pluralisation', () => {
  it('uses singular only for exactly one', () => {
    expect(formatCount(0, 'error')).toBe('0 errors');
    expect(formatCount(1, 'error')).toBe('1 error');
    expect(formatCount(2, 'error')).toBe('2 errors');
    expect(formatCount(1, 'attempt')).toBe('1 attempt');
    expect(formatCount(3, 'attempt')).toBe('3 attempts');
    expect(formatCount(1, 'index', 'indices')).toBe('1 index');
    expect(formatCount(2, 'index', 'indices')).toBe('2 indices');
    expect(formatCount(Number.NaN, 'error')).toBe('0 errors');
  });
});

describe('formatTokens', () => {
  it('formats plain, thousands and millions with grouping/suffixes', () => {
    expect(formatTokens(0)).toBe('0');
    expect(formatTokens(999)).toBe('999');
    expect(formatTokens(9999)).toBe('9,999');
    expect(formatTokens(10000)).toBe('10.0k');
    expect(formatTokens(12345)).toBe('12.3k');
    expect(formatTokens(999999)).toBe('1000.0k');
    expect(formatTokens(1_000_000)).toBe('1.00M');
    expect(formatTokens(1_234_567)).toBe('1.23M');
    expect(formatTokens(Number.NaN)).toBe('—');
  });
});

describe('timezone helpers', () => {
  it('formats UTC instants and ranges explicitly', () => {
    expect(formatUtcInstant('2026-12-26T15:40:00.000Z')).toBe('2026-12-26 15:40:00');
    expect(formatUtcTimestamp('2026-12-26T15:40:00.000Z')).toBe('2026-12-26 15:40:00 UTC');
    expect(formatUtcTimestamp(Date.UTC(2026, 0, 2, 3, 4, 5))).toBe('2026-01-02 03:04:05 UTC');
    expect(formatUtcRange('2026-12-19T17:37:48.857Z', '2026-12-26T17:37:48.857Z')).toBe(
      '2026-12-19 17:37:48 → 2026-12-26 17:37:48 UTC',
    );
    expect(formatUtcInstant(null)).toBe('—');
    expect(formatUtcTimestamp('bogus')).toBe('—');
    expect(formatUtcRange(undefined, '2026-12-26T00:00:00Z')).toBe('— → 2026-12-26 00:00:00 UTC');
  });

  it('formats UTC offsets from getTimezoneOffset minutes', () => {
    expect(formatUtcOffset(0)).toBe('UTC+00:00');
    expect(formatUtcOffset(-180)).toBe('UTC+03:00');
    expect(formatUtcOffset(-330)).toBe('UTC+05:30');
    expect(formatUtcOffset(300)).toBe('UTC-05:00');
    expect(formatUtcOffset(45)).toBe('UTC-00:45');
    expect(formatUtcOffset(Number.NaN)).toBe('UTC+00:00');
  });

  it('labels local timestamps with an explicit zone and local wall-clock digits', () => {
    const ms = Date.UTC(2026, 11, 26, 15, 40, 0);
    const date = new Date(ms);
    const pad = (n: number) => String(n).padStart(2, '0');
    const expectedDigits = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
    expect(formatLocalTimestamp(ms)).toBe(`${expectedDigits} ${formatUtcOffset(date.getTimezoneOffset())}`);
    expect(formatLocalTimestamp(ms)).toMatch(/UTC[+-]\d\d:\d\d$/);
    expect(formatLocalTimestamp(null)).toBe('—');
    expect(localZoneLabel(date)).toBe(formatUtcOffset(date.getTimezoneOffset()));
  });
});

describe('settings key-row detection', () => {
  it('marks secret/key/token rows as key settings and not base URLs', () => {
    expect(isKeySetting({ name: 'api_key', kind: 'secret' })).toBe(true);
    expect(isKeySetting({ name: 'tools_api_key', kind: 'string' })).toBe(true);
    expect(isKeySetting({ name: 'mcp_token', kind: 'string' })).toBe(true);
    expect(isKeySetting({ name: 'base_url', kind: 'string' })).toBe(false);
    expect(isKeySetting({ name: 'tools_base_url', kind: 'string' })).toBe(false);
    expect(isKeySetting({ name: 'timeout_ms', kind: 'string' })).toBe(false);
  });
});
