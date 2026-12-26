// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import { DropdownMenu, DropdownMenuItem } from './DropdownMenu';

const tick = async () => {
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
  await Promise.resolve();
};

function setup(onSelect: (item: string) => void = () => {}) {
  const host = document.createElement('div');
  document.body.appendChild(host);
  const dispose = render(
    () => (
      <div data-clip style={{ overflow: 'hidden', height: '24px' }}>
        <table>
          <tbody>
            <tr>
              <td>
                <DropdownMenu triggerLabel="Plugin actions">
                  <DropdownMenuItem onSelect={() => onSelect('remove')}>Remove plugin</DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => onSelect('view')}>View details</DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => onSelect('copy')}>Copy plugin id</DropdownMenuItem>
                </DropdownMenu>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    ),
    host,
  );
  const trigger = () => host.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!;
  return { host, dispose, trigger };
}

describe('DropdownMenu root rendering (D276)', () => {
  beforeEach(() => {
    // computePosition/autoUpdate run in jsdom: give the trigger a real rect.
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      x: 200,
      y: 100,
      width: 32,
      height: 32,
      top: 100,
      left: 200,
      right: 232,
      bottom: 132,
      toJSON: () => ({}),
    } as DOMRect);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    document.body.innerHTML = '';
  });

  it('portals the menu to document.body as a fixed layer outside the clipped row', async () => {
    const { trigger, dispose } = setup();
    expect(trigger()).toBeTruthy();
    trigger().click();
    await tick();
    const menu = document.querySelector<HTMLElement>('[role="menu"]');
    expect(menu).toBeTruthy();
    // Solid's Portal mounts into a wrapper div directly under document.body, outside the row.
    expect(menu!.parentElement!.parentElement).toBe(document.body);
    expect(menu!.parentElement!.contains(trigger())).toBe(false);
    expect(menu!.closest('[data-clip]')).toBeNull();
    expect(menu!.style.position).toBe('fixed');
    expect(menu!.className).toContain('z-[10100]');
    expect(menu!.querySelectorAll('[role="menuitem"]')).toHaveLength(3);
    expect(document.body.querySelectorAll('[role="menu"]')).toHaveLength(1);
    dispose();
  });

  it('wires aria-haspopup, aria-expanded and aria-controls to the menu id', async () => {
    const { trigger, dispose } = setup();
    expect(trigger().getAttribute('aria-haspopup')).toBe('menu');
    expect(trigger().getAttribute('aria-expanded')).toBe('false');
    trigger().click();
    await tick();
    const menu = document.querySelector('[role="menu"]')!;
    expect(trigger().getAttribute('aria-expanded')).toBe('true');
    expect(trigger().getAttribute('aria-controls')).toBe(menu.id);
    expect(menu.id).toBeTruthy();
    dispose();
  });

  it('selecting an item calls onSelect once, closes the menu and restores focus to the trigger', async () => {
    const onSelect = vi.fn();
    const { trigger, dispose } = setup(onSelect);
    trigger().focus();
    trigger().click();
    await tick();
    const item = Array.from(document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')).find(
      (el) => el.textContent?.includes('Remove plugin'),
    )!;
    item.click();
    await tick();
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith('remove');
    expect(document.querySelector('[role="menu"]')).toBeNull();
    expect(document.activeElement).toBe(trigger());
    dispose();
  });

  it('Escape closes the menu and returns focus to the trigger', async () => {
    const { trigger, dispose } = setup();
    trigger().click();
    await tick();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await tick();
    expect(document.querySelector('[role="menu"]')).toBeNull();
    expect(document.activeElement).toBe(trigger());
    dispose();
  });

  it('closes on pointerdown outside, stays open on pointerdown inside the portaled menu', async () => {
    const { trigger, dispose } = setup();
    trigger().click();
    await tick();
    const menu = document.querySelector('[role="menu"]')!;
    menu.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }));
    await tick();
    expect(document.querySelector('[role="menu"]')).toBeTruthy();
    document.body.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }));
    await tick();
    expect(document.querySelector('[role="menu"]')).toBeNull();
    dispose();
  });

  it('ArrowDown opens on the first item and ArrowUp opens on the last; Home/End move', async () => {
    const { trigger, dispose } = setup();
    trigger().dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    await tick();
    let items = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]'));
    expect(document.activeElement).toBe(items[0]);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }));
    expect(document.activeElement).toBe(items[2]);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }));
    expect(document.activeElement).toBe(items[0]);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    expect(document.activeElement).toBe(items[1]);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await tick();
    trigger().dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
    await tick();
    items = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]'));
    expect(document.activeElement).toBe(items[2]);
    dispose();
  });
});
