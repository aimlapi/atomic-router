import type { Price, PriceRule } from './types';

/** 1e30 is the `sort_price` sentinel for "no matching rule" (spec/data-shapes §3). */
export const SORT_PRICE_SENTINEL = 1e30;

export function formatUsd(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  if (amount === 0) return '$0.00';
  const abs = Math.abs(amount);
  const digits = abs >= 1 ? 2 : abs >= 0.01 ? 4 : 6;
  return `$${amount.toFixed(digits).replace(/0+$/, '').replace(/\.$/, '')}`;
}

/** Money with fixed 2 decimals (dashboard totals). */
export function formatUsdFixed(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  const abs = Math.abs(amount);
  if (abs > 0 && abs < 0.01) return `$${amount.toFixed(6)}`;
  return `$${amount.toFixed(2)}`;
}

export function formatMs(ms: number | null | undefined): string {
  const value = Number(ms ?? 0);
  if (!Number.isFinite(value)) return '—';
  if (value < 1000) return `${Math.round(value)} ms`;
  if (value < 60_000) return `${(value / 1000).toFixed(2)} s`;
  const minutes = Math.floor(value / 60_000);
  const seconds = Math.round((value % 60_000) / 1000);
  return `${minutes}m ${seconds}s`;
}

export function formatTokens(tokens: number | null | undefined): string {
  const value = Number(tokens ?? 0);
  if (!Number.isFinite(value)) return '—';
  if (value < 10_000) return value.toLocaleString('en-US');
  if (value < 1_000_000) return `${(value / 1000).toFixed(1)}k`;
  return `${(value / 1_000_000).toFixed(2)}M`;
}

export function formatCompact(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  return amount.toLocaleString('en-US');
}

export function formatTimestamp(ms: number | null | undefined): string {
  if (!ms) return '—';
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return '—';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatRelative(ms: number | null | undefined): string {
  if (!ms) return '—';
  const diff = Date.now() - ms;
  if (diff < 0) return 'just now';
  const sec = Math.floor(diff / 1000);
  if (sec < 60) return `${sec}s ago`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m ago`;
  const hours = Math.floor(min / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 30) return `${days}d ago`;
  return formatTimestamp(ms);
}

const MEASURE_LABELS: Record<string, string> = {
  input_tokens: 'input tokens',
  output_tokens: 'output tokens',
  cached_input_tokens: 'cached input',
  requests: 'request',
  seconds: 'second',
  images: 'image',
  calls: 'call',
  tokens: 'tokens',
};

export function measureLabel(measure: string): string {
  return MEASURE_LABELS[measure] ?? measure;
}

export function formatPer(per: number): string {
  if (per === 1) return '';
  if (per === 1000) return ' / 1K';
  if (per === 1_000_000) return ' / 1M';
  if (per === 1_000_000_000) return ' / 1B';
  return ` / ${formatCompact(per)}`;
}

export function formatRate(rate: number): string {
  if (rate === 0) return '$0';
  if (rate >= 0.01) return `$${Number(rate.toPrecision(6))}`;
  return `$${Number(rate.toPrecision(4))}`;
}

export function formatRule(rule: PriceRule): string {
  return `${formatRate(rule.rate)}${formatPer(rule.per)} ${measureLabel(rule.measure)}`;
}

export function formatPrice(price: Price | null | undefined): string {
  if (!price || !price.rules || price.rules.length === 0) return 'free';
  return price.rules.map(formatRule).join(' · ');
}

export function formatSortPrice(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount) || amount >= SORT_PRICE_SENTINEL) return '—';
  return formatUsd(amount);
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

/** Compact duration for catalog_ttl_s (86400 -> "1d", 3600 -> "1h"). */
export function formatTtl(seconds: number | null | undefined): string {
  const value = Number(seconds ?? 0);
  if (!Number.isFinite(value) || value <= 0) return 'static';
  if (value % 86400 === 0) return `${value / 86400}d`;
  if (value % 3600 === 0) return `${value / 3600}h`;
  if (value % 60 === 0) return `${value / 60}m`;
  return `${value}s`;
}

export function shortHash(value: string | null | undefined, length = 10): string {
  if (!value) return '—';
  return value.length > length ? `${value.slice(0, length)}…` : value;
}

export function prettyJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

/** "0 errors" / "1 error" / "2 errors" — count + pluralised noun. */
export function formatCount(count: number, singular: string, plural?: string): string {
  const value = Number.isFinite(count) ? count : 0;
  return `${value} ${value === 1 ? singular : (plural ?? `${singular}s`)}`;
}

/** Normalises a timestamp that may be unix seconds or milliseconds to ms (null for 0/invalid). */
export function unixMs(value: number | null | undefined): number | null {
  if (value === null || value === undefined || !Number.isFinite(value) || value <= 0) return null;
  return value < 1e12 ? value * 1000 : value;
}
