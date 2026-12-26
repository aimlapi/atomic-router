import { Icon } from '../lib/icons';
import { Select } from './Select';

const LIMIT_OPTIONS = [
  { label: '20', value: '20' },
  { label: '50', value: '50' },
  { label: '100', value: '100' },
];

/** Port of aimlapi-front common/Pagination.vue (solid getter/callback API). */
export function Pagination(props: {
  total: number;
  limit: number;
  page: number;
  totalPages: number;
  rangeStart: number;
  rangeEnd: number;
  onPage: (page: number) => void;
  onLimit: (limit: number) => void;
}) {
  const pageOptions = () =>
    Array.from({ length: Math.max(1, props.totalPages) }, (_, i) => ({
      label: String(i + 1),
      value: String(i + 1),
    }));
  return (
    <div class="mt-3 mb-4 flex flex-wrap items-center justify-end gap-4">
      <div class="flex items-center gap-2">
        <Select
          value={String(props.limit)}
          items={LIMIT_OPTIONS}
          position="top"
          onValueChange={(value) => {
            const n = parseInt(value, 10);
            if (!Number.isNaN(n) && n >= 1) props.onLimit(n);
          }}
          class="w-20"
        />
        <span class="text-sm whitespace-nowrap text-muted-foreground">Rows per page</span>
      </div>
      <span class="text-sm whitespace-nowrap text-muted-foreground">
        <span class="text-foreground">
          {props.rangeStart}-{props.rangeEnd}
        </span>{' '}
        of <span class="text-foreground">{props.total}</span>
      </span>
      <div class="flex items-center gap-2">
        <Select
          value={String(props.page)}
          items={pageOptions()}
          position="top"
          onValueChange={(value) => props.onPage(parseInt(value, 10))}
          class="w-20"
        />
        <span class="text-sm whitespace-nowrap text-muted-foreground">of {props.totalPages} pages</span>
      </div>
      <div class="flex items-center gap-1">
        <button
          type="button"
          class="rounded-md border border-border p-2 text-muted-foreground hover:bg-muted disabled:cursor-not-allowed disabled:opacity-40"
          disabled={props.page <= 1}
          aria-label="Previous page"
          onClick={() => props.onPage(props.page - 1)}
        >
          <Icon name="ph:caret-left" class="size-4" />
        </button>
        <button
          type="button"
          class="rounded-md border border-border p-2 text-muted-foreground hover:bg-muted disabled:cursor-not-allowed disabled:opacity-40"
          disabled={props.page >= props.totalPages}
          aria-label="Next page"
          onClick={() => props.onPage(props.page + 1)}
        >
          <Icon name="ph:caret-right" class="size-4" />
        </button>
      </div>
    </div>
  );
}
