// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { ToolEntry, ToolListResponse } from '../lib/types';

const api = vi.hoisted(() => ({
  tools: {
    list: vi.fn(),
    search: vi.fn(),
    setPrice: vi.fn(),
    resetPrice: vi.fn(),
  },
}));

vi.mock('../lib/api', () => ({
  adminApi: api,
  errorText: (error: unknown) => (error instanceof Error ? error.message : String(error)),
}));

import { Tools } from './Tools';

const price = { currency: 'USD', rules: [{ measure: 'calls', rate: 0.01, per: 1 }] };

function tool(index: number, full = false): ToolEntry {
  const local = `tool${String(index).padStart(4, '0')}`;
  return {
    plugin_id: 'local:big',
    plugin_key: 'local:big',
    kind: 'tool',
    local_name: local,
    mcp_name: `local_big__${local}`,
    description: `synthetic entry ${index}`,
    ...(full ? { input_schema: { type: 'object', title: `schema ${index}` }, output_schema: null } : {}),
    tags: ['synthetic'],
    plugin_price: price,
    price,
    price_source: 'plugin',
    sort_price: 0.01,
    refreshed_at: 1,
  };
}

function page(items: ToolEntry[], next: string | null, total: number): ToolListResponse {
  return { items, next_cursor: next, total };
}

describe('Tools page server paging (D299)', () => {
  beforeEach(() => {
    api.tools.list.mockReset();
    api.tools.search.mockReset();
    api.tools.setPrice.mockReset();
    api.tools.resetPrice.mockReset();
    api.tools.list.mockImplementation(async (args?: { cursor?: string; q?: string; fields?: string }) => {
      if (args?.q) {
        return page([tool(0, args.fields === 'full')], null, 1);
      }
      if (args?.cursor === 'page-2-cursor') {
        return page([tool(101), tool(102)], null, 103);
      }
      return page([tool(0), tool(1), tool(2)], 'page-2-cursor', 103);
    });
    api.tools.search.mockResolvedValue({ items: [] });
  });
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('loads 100-row summary pages, walks next/prev cursors and searches via q', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <Tools />, host);
    await vi.waitFor(() => expect(api.tools.list).toHaveBeenCalledTimes(1));
    expect(api.tools.list.mock.calls[0][0]).toMatchObject({ limit: 100, fields: 'summary' });
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(3));
    expect(host.textContent).toContain('1-3');
    expect(host.textContent).toContain('of 103');

    // Next page requests the previous page's last mcp_name as cursor.
    host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!.click();
    await vi.waitFor(() => expect(api.tools.list).toHaveBeenCalledTimes(2));
    expect(api.tools.list.mock.calls[1][0]).toMatchObject({ limit: 100, cursor: 'page-2-cursor', fields: 'summary' });
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(2));
    expect(host.textContent).toContain('101-102');
    expect(host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!.disabled).toBe(true);

    // Previous returns to the first page from the cursor stack.
    host.querySelector<HTMLButtonElement>('button[aria-label="Previous page"]')!.click();
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(3));
    expect(api.tools.list.mock.calls.at(-1)?.[0]).toMatchObject({ limit: 100, fields: 'summary' });
    expect(api.tools.list.mock.calls.at(-1)?.[0].cursor).toBeUndefined();

    // The table filter is a debounced server-side FTS `q` search.
    const input = host.querySelector<HTMLInputElement>('input[placeholder="Search catalog entries (FTS)…"]')!;
    input.value = 'image';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await vi.waitFor(() => expect(api.tools.list.mock.calls.some((call) => call[0]?.q === 'image')).toBe(true), {
      timeout: 1000,
    });
    const qCall = api.tools.list.mock.calls.find((call) => call[0]?.q === 'image')!;
    expect(qCall[0]).toMatchObject({ limit: 100, fields: 'summary', q: 'image' });
    dispose();
  });

  it('opens the detail dialog with a lazy fields=full fetch for summary rows', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <Tools />, host);
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(3));
    const nameButton = Array.from(host.querySelectorAll('button')).find(
      (button) => button.textContent?.includes('local_big__tool0000'),
    )!;
    nameButton.click();
    await vi.waitFor(() =>
      expect(
        api.tools.list.mock.calls.some(
          (call) => call[0]?.q === 'local_big__tool0000' && call[0]?.fields === 'full',
        ),
      ).toBe(true),
    );
    await vi.waitFor(() => expect(document.body.textContent).toContain('schema 0'));
    dispose();
  });
});
