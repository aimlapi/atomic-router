// Format helpers for kit components (DataTable cells, MetricCard, Chart).
// Replaces moment + vue-currency-input from aimlapi-front.

export function formatMoney(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  if (amount === 0) return '$0.00';
  const abs = Math.abs(amount);
  const digits = abs >= 1 ? 2 : abs >= 0.01 ? 4 : 6;
  return `$${amount.toFixed(digits).replace(/0+$/, '').replace(/\.$/, '')}`;
}

export function formatMoneyFixed(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  const abs = Math.abs(amount);
  if (abs > 0 && abs < 0.01) return `$${amount.toFixed(6)}`;
  return `$${amount.toFixed(2)}`;
}

export function formatCompact(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  return amount.toLocaleString('en-US');
}

export function formatShortNumber(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  const abs = Math.abs(amount);
  if (abs < 1000) return String(Math.round(amount));
  if (abs < 1_000_000) return `${(amount / 1000).toFixed(1).replace(/\.0$/, '')}k`;
  if (abs < 1_000_000_000) return `${(amount / 1_000_000).toFixed(1).replace(/\.0$/, '')}M`;
  return `${(amount / 1_000_000_000).toFixed(1).replace(/\.0$/, '')}B`;
}

export function formatTokens(value: number | null | undefined): string {
  const amount = Number(value ?? 0);
  if (!Number.isFinite(amount)) return '—';
  if (amount < 10_000) return amount.toLocaleString('en-US');
  if (amount < 1_000_000) return `${(amount / 1000).toFixed(1)}k`;
  return `${(amount / 1_000_000).toFixed(2)}M`;
}

export function formatDuration(ms: number | null | undefined): string {
  const value = Number(ms ?? 0);
  if (!Number.isFinite(value)) return '—';
  if (value < 1000) return `${Math.round(value)} ms`;
  if (value < 60_000) return `${(value / 1000).toFixed(2)} s`;
  const minutes = Math.floor(value / 60_000);
  const seconds = Math.round((value % 60_000) / 1000);
  return `${minutes}m ${seconds}s`;
}

function asDate(value: string | number | Date | null | undefined): Date | null {
  if (value === null || value === undefined || value === '') return null;
  const date = value instanceof Date ? value : new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

function pad(n: number): string {
  return String(n).padStart(2, '0');
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** Moment-style date formatting for DataTable `dateFormat` columns (no moment dependency). */
export function formatDate(value: string | number | Date | null | undefined, format = 'MMM DD, YYYY'): string {
  const date = asDate(value);
  if (!date) return '—';
  switch (format) {
    case 'calendar': {
      const diff = Date.now() - date.getTime();
      if (diff >= 0 && diff < 60_000) return 'a few seconds ago';
      if (diff >= 0 && diff < 3_600_000) return `${Math.floor(diff / 60_000)} minutes ago`;
      if (diff >= 0 && diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} hours ago`;
      return `${MONTHS[date.getMonth()]} ${date.getDate()}, ${date.getFullYear()}`;
    }
    case 'YYYY-MM-DD':
      return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
    case 'YYYY-MM-DD HH:mm':
    case 'YYYY-MM-DD HH:mm:ss':
      return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}${format.endsWith('ss') ? `:${pad(date.getSeconds())}` : ''}`;
    case 'HH:mm':
      return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
    case 'MMM DD':
      return `${MONTHS[date.getMonth()]} ${pad(date.getDate())}`;
    case 'MMM DD, YYYY':
      return `${MONTHS[date.getMonth()]} ${pad(date.getDate())}, ${date.getFullYear()}`;
    case 'iso':
      return date.toISOString();
    default:
      return `${MONTHS[date.getMonth()]} ${pad(date.getDate())}, ${date.getFullYear()} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
  }
}

export function relativeTime(value: string | number | Date | null | undefined): string {
  const date = asDate(value);
  if (!date) return '—';
  const diff = Date.now() - date.getTime();
  if (diff < 0) return 'just now';
  const sec = Math.floor(diff / 1000);
  if (sec < 60) return `${sec}s ago`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m ago`;
  const hours = Math.floor(min / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 30) return `${days}d ago`;
  return formatDate(date, 'YYYY-MM-DD');
}
