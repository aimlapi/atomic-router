import { focusRing } from './ui/button-variants';
import { A, useLocation } from '@solidjs/router';
import { For, Show, createSignal, type ParentProps } from 'solid-js';
import { signOut } from '../lib/auth';
import { cn } from '../lib/cn';
import { theme, toggleTheme } from '../lib/theme';
import { Icon } from './ui/Icon';

const NAV: { href: string; label: string; icon: string; prominent?: boolean }[] = [
  { href: '/', label: 'Overview', icon: 'dashboard' },
  { href: '/connect', label: 'Connect', icon: 'key', prominent: true },
  { href: '/plugins', label: 'Plugins', icon: 'plug' },
  { href: '/models', label: 'Models', icon: 'cpu' },
  { href: '/tools', label: 'Tools & media', icon: 'wrench' },
  { href: '/settings', label: 'Settings', icon: 'sliders' },
  { href: '/aliases', label: 'Aliases', icon: 'link' },
  { href: '/records', label: 'Records', icon: 'history' },
];

function isActive(pathname: string, href: string) {
  if (href === '/') return pathname === '/';
  return pathname === href || pathname.startsWith(`${href}/`);
}

export function Layout(props: ParentProps) {
  const location = useLocation();
  const [mobileOpen, setMobileOpen] = createSignal(false);

  // A function, not a JSX value: the same expression must create a fresh subtree for the
  // desktop aside and the mobile overlay (Solid moves a JSX value between parents).
  const sidebar = () => (
    <div class="flex h-full w-60 shrink-0 flex-col border-r border-sidebar-border bg-sidebar text-sidebar-foreground">
      <div class="flex items-center gap-2.5 px-4 pt-5 pb-4">
        <div class="flex size-8 items-center justify-center rounded-lg bg-brand text-white shadow-sm">
          <Icon name="branch" class="size-4" />
        </div>
        <div class="leading-tight">
          <div class="text-sm font-semibold text-foreground">atomic-router</div>
          <div class="text-[11px] font-medium tracking-wide text-muted-foreground uppercase">admin</div>
        </div>
      </div>
      <nav class="custom-scrollbar flex-1 overflow-y-auto px-3 py-2">
        <For each={NAV}>
          {(item) => (
            <A
              href={item.href}
              end={item.href === '/'}
              onClick={() => setMobileOpen(false)}
              class={cn(
                'mb-[2px] flex items-center gap-2 rounded-md p-2 text-sm transition-all duration-200 ease-in hover:bg-sidebar-accent',
                focusRing,
                isActive(location.pathname, item.href)
                  ? 'bg-sidebar-accent font-medium text-sidebar-accent-foreground'
                  : item.prominent
                    ? 'bg-brand/10 font-medium text-brand hover:bg-brand/15'
                    : 'text-sidebar-foreground',
              )}
            >
              <Icon name={item.icon} class="size-4" />
              <span>{item.label}</span>
            </A>
          )}
        </For>
      </nav>
      <div class="border-t border-sidebar-border p-3">
        <div class="flex items-center justify-between gap-1">
          <button
            type="button"
            onClick={toggleTheme}
            class={cn('flex flex-1 items-center gap-2 rounded-md p-2 text-sm text-sidebar-foreground transition-colors hover:bg-sidebar-accent', focusRing)}
            title="Toggle light / dark theme"
          >
            <Icon name={theme() === 'dark' ? 'sun' : 'moon'} class="size-4" />
            <span>{theme() === 'dark' ? 'Light mode' : 'Dark mode'}</span>
          </button>
          <button
            type="button"
            onClick={() => signOut()}
            class={cn('flex items-center gap-2 rounded-md p-2 text-sm text-sidebar-foreground transition-colors hover:bg-sidebar-accent', focusRing)}
            title="Sign out (forget the admin token)"
            aria-label="Sign out"
          >
            <Icon name="logout" class="size-4" />
          </button>
        </div>
      </div>
    </div>
  );

  return (
    <div class="flex min-h-dvh w-full bg-background">
      <aside class="sticky top-0 hidden h-dvh lg:block">{sidebar()}</aside>

      <Show when={mobileOpen()}>
        <div class="fixed inset-0 z-50 flex lg:hidden">
          <div class="fixed inset-0 bg-black/50" onClick={() => setMobileOpen(false)} />
          <div class="relative z-10 h-full">{sidebar()}</div>
        </div>
      </Show>

      <div class="flex min-w-0 flex-1 flex-col">
        <header class="sticky top-0 z-40 flex items-center gap-3 border-b border-border bg-background/80 px-4 py-3 backdrop-blur lg:hidden">
          <button
            type="button"
            class={cn('flex size-9 items-center justify-center rounded-md text-foreground hover:bg-accent', focusRing)}
            aria-label="Open navigation"
            onClick={() => setMobileOpen(true)}
          >
            <Icon name="menu" class="size-5" />
          </button>
          <div class="text-sm font-semibold">atomic-router admin</div>
        </header>
        <main class="mx-auto w-full max-w-[1440px] flex-1 px-4 py-6 sm:px-6 lg:px-8 lg:py-8">
          {props.children}
        </main>
      </div>
    </div>
  );
}
