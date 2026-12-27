// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { render } from 'solid-js/web';
import { ErrorState } from './ErrorState';

describe('ErrorState actionable envelope (D264)', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('renders message, hint, example with copy, docs link and raw details disclosure', () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const error = {
      code: 'invalid_request',
      message: 'registry source must be owner/repo',
      details: {
        field: 'source',
        hint: 'Use owner/repo or the GitHub URL.',
        example: 'aimlapi/atomic-router-plugins',
        docs: 'https://github.com/aimlapi/atomic-router/blob/main/docs/plugins.md#install-update-remove',
      },
    };
    const dispose = render(() => <ErrorState error={error} />, host);
    const alert = host.querySelector('[role="alert"]')!;
    expect(alert.textContent).toContain('registry source must be owner/repo');
    expect(alert.textContent).toContain('Use owner/repo or the GitHub URL.');
    expect(alert.textContent).toContain('aimlapi/atomic-router-plugins');
    const docs = alert.querySelector<HTMLAnchorElement>('a[href*="plugins.md#install-update-remove"]');
    expect(docs).toBeTruthy();
    expect(docs!.getAttribute('target')).toBe('_blank');
    expect(docs!.getAttribute('rel')).toBe('noreferrer noopener');
    expect(alert.querySelector('details summary')?.textContent).toBe('Details');
    expect(alert.textContent).toContain('"field": "source"');
    expect(alert.querySelector('button[aria-label="Copy example"]')).toBeTruthy();
    dispose();
  });

  it('omits hint/example/docs when the envelope is plain', () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const dispose = render(() => <ErrorState error={new Error('boom')} />, host);
    const alert = host.querySelector('[role="alert"]')!;
    expect(alert.textContent).toContain('boom');
    expect(alert.querySelector('details')).toBeNull();
    expect(alert.querySelector('a')).toBeNull();
    dispose();
  });
});
