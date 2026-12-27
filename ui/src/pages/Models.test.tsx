// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { Model } from '../lib/types';

const api = vi.hoisted(() => ({
  models: { list: vi.fn(), setPrice: vi.fn(), resetPrice: vi.fn() },
}));

vi.mock('../lib/api', () => ({
  adminApi: api,
  errorText: (error: unknown) => (error instanceof Error ? error.message : String(error)),
}));

import { Models } from './Models';

const price = { currency: 'USD', rules: [{ measure: 'input_tokens', rate: 1, per: 1_000_000 }] };

function model(index: number): Model {
  const name = `model-${String(index).padStart(3, '0')}`;
  return {
    plugin_id: 'local:big',
    plugin_key: 'local:big',
    surface: 'chat',
    declared_name: name,
    name,
    capabilities: [],
    plugin_price: price,
    price,
    price_source: 'plugin',
    sort_price: index / 1000,
    refreshed_at: 1,
  };
}

describe('Models page paging (D299)', () => {
  beforeEach(() => {
    api.models.list.mockReset();
    api.models.setPrice.mockReset();
    api.models.resetPrice.mockReset();
    api.models.list.mockResolvedValue({ items: Array.from({ length: 150 }, (_, i) => model(i)) });
  });
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('slices the table to 100 rows per page and resets to page 1 on filter', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <Models />, host);
    await vi.waitFor(() => expect(api.models.list).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(100));
    expect(host.textContent).toContain('1-100');
    expect(host.textContent).toContain('of 150');

    const next = host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!;
    expect(next.disabled).toBe(false);
    next.click();
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(50));
    expect(host.textContent).toContain('101-150');
    expect(host.querySelector<HTMLButtonElement>('button[aria-label="Next page"]')!.disabled).toBe(true);

    // Filtering resets the page to 1 and slices the filtered rows.
    const input = host.querySelector<HTMLInputElement>('input')!;
    input.value = 'model-014';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await vi.waitFor(() => expect(host.querySelectorAll('tbody tr').length).toBe(1));
    expect(host.textContent).toContain('1-1');
    expect(host.textContent).toContain('of 1');
    expect(host.textContent).toContain('model-014');
    dispose();
  });
});
