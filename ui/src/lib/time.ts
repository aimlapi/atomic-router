import { formatTimestamp } from './format';

function toDate(value: string | number | null | undefined): Date | null {
  if (value === null || value === undefined || value === '') return null;
  const date = typeof value === 'number' ? new Date(value) : new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

/** UTC wall-clock "YYYY-MM-DD HH:MM:SS" (or "—"); used for Analytics range/generated timestamps. */
export function formatUtcInstant(value: string | number | null | undefined): string {
  const date = toDate(value);
  if (!date) return '—';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getUTCFullYear()}-${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())} ${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}:${pad(date.getUTCSeconds())}`;
}

export function formatUtcTimestamp(value: string | number | null | undefined): string {
  const instant = formatUtcInstant(value);
  return instant === '—' ? instant : `${instant} UTC`;
}

export function formatUtcRange(from: string | number | null | undefined, to: string | number | null | undefined): string {
  return `${formatUtcInstant(from)} → ${formatUtcTimestamp(to)}`;
}

/** "UTC+03:00" / "UTC-05:00" / "UTC+00:00" from JS `Date.getTimezoneOffset()` minutes (east positive). */
export function formatUtcOffset(offsetMinutes: number): string {
  const east = Number.isFinite(offsetMinutes) ? -Math.trunc(offsetMinutes) : 0;
  const sign = east >= 0 ? '+' : '-';
  const abs = Math.abs(east);
  const hours = String(Math.floor(abs / 60)).padStart(2, '0');
  const minutes = String(abs % 60).padStart(2, '0');
  return `UTC${sign}${hours}:${minutes}`;
}

/** Local timezone label for the browser, e.g. "UTC+03:00". */
export function localZoneLabel(date: Date = new Date()): string {
  return formatUtcOffset(date.getTimezoneOffset());
}

/** Local wall-clock timestamp with an explicit zone suffix, or "—". */
export function formatLocalTimestamp(value: string | number | null | undefined): string {
  const date = toDate(value);
  if (!date) return '—';
  return `${formatTimestamp(date.getTime())} ${localZoneLabel(date)}`;
}
