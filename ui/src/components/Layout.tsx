import { useLocation } from '@solidjs/router';
import { For, Show, createEffect, createSignal, type ParentProps } from 'solid-js';
import { signOut } from '../lib/auth';
import { DOCS_TREE_URL } from '../lib/docs';
import { AppLogoMark, Icon, SidebarLink, ThemeToggle, cn } from '../uikit';
import { UpdateBanner } from './UpdateBanner';

interface NavItem {
  href: string;
  label: string;
  icon: string;
  external?: boolean;
}

/** Workflow order (D275): Overview, then set up → observe → router-level settings. */
const NAV_GROUPS: { label?: string; items: NavItem[] }[] = [
  { items: [{ href: '/', label: 'Overview', icon: 'ph:squares-four-duotone' }] },
  {
    label: 'Set up',
    items: [
      { href: '/connect', label: 'Connect', icon: 'ph:key-duotone' },
      { href: '/plugins', label: 'Plugins', icon: 'ph:plug-duotone' },
      { href: '/models', label: 'Models', icon: 'ph:cpu-duotone' },
      { href: '/tools', label: 'Tools & media', icon: 'ph:wrench-duotone' },
      { href: '/aliases', label: 'Aliases', icon: 'ph:link-duotone' },
    ],
  },
  {
    label: 'Observe',
    items: [
      { href: '/records', label: 'Records', icon: 'ph:clock-counter-clockwise-duotone' },
      { href: '/analytics', label: 'Analytics', icon: 'ph:chart-bar-duotone' },
    ],
  },
  {
    label: 'Router',
    items: [
      { href: '/settings', label: 'Settings', icon: 'ph:gear-duotone' },
      { href: DOCS_TREE_URL, label: 'Docs', icon: 'ph:book-open', external: true },
    ],
  },
];

function isActive(pathname: string, href: string) {
  if (href === '/') return pathname === '/';
  return pathname === href || pathname.startsWith(`${href}/`);
}

export function Layout(props: ParentProps) {
  const location = useLocation();
  const [mobileOpen, setMobileOpen] = createSignal(false);

  createEffect(() => {
    location.pathname;
    setMobileOpen(false);
  });

  // A function, not a JSX value: the same expression must create a fresh subtree for the
  // desktop aside and the mobile overlay (Solid moves a JSX value between parents).
  const sidebar = () => (
    <div class="flex h-screen max-h-[100dvh] w-[180px] shrink-0 flex-col overflow-x-hidden border-r border-sidebar-border bg-sidebar shadow-xs">
      <header class="h-14 shrink-0 border-b border-sidebar-border">
        <div class="flex h-14 min-w-0 items-center gap-2 px-2">
          <a
            href="/"
            aria-label="Go to Overview"
            class="flex min-w-0 items-center gap-2 rounded-md outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-sidebar"
          >
            <AppLogoMark class="h-6 w-6 text-foreground" cutoutClass="fill-sidebar" />
            <span class="min-w-0 flex-1 leading-tight">
              <span class="block truncate text-sm font-bold tracking-tight text-foreground">atomic-router</span>
              <span class="block truncate text-[10px] font-medium tracking-wider text-muted-foreground uppercase">
                AI/ML API
              </span>
            </span>
          </a>
        </div>
      </header>
      <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-x-hidden overflow-y-auto px-2 pt-4 pb-4">
        <For each={NAV_GROUPS}>
          {(group) => (
            <nav aria-label={group.label ?? 'Overview'}>
              <Show when={group.label}>
                <p class="px-2 pb-1.5 text-[11px] leading-none font-semibold tracking-wider text-muted-foreground uppercase">
                  {group.label}
                </p>
              </Show>
              <ul class="mt-1 flex flex-col gap-1">
                <For each={group.items}>
                  {(item) => (
                    <li>
                      <Show
                        when={!item.external}
                        fallback={
                          <a
                            href={item.href}
                            target="_blank"
                            rel="noreferrer noopener"
                            title="Docs (opens in a new tab)"
                            aria-label="Docs (opens in a new tab)"
                            class="flex items-center gap-2.5 rounded-md px-2.5 py-[7px] text-[13px] leading-snug text-muted-foreground transition-colors select-none outline-none hover:bg-sidebar-accent hover:text-sidebar-accent-foreground focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background"
                            onClick={() => setMobileOpen(false)}
                          >
                            <Icon name={item.icon} class="h-4! w-4! shrink-0" />
                            <span class="truncate">{item.label} ↗</span>
                          </a>
                        }
                      >
                        <SidebarLink
                          href={item.href}
                          icon={item.icon}
                          label={item.label}
                          active={isActive(location.pathname, item.href)}
                          onClick={() => setMobileOpen(false)}
                        >
                          {item.label}
                        </SidebarLink>
                      </Show>
                    </li>
                  )}
                </For>
              </ul>
            </nav>
          )}
        </For>
      </div>
      <div class="border-t border-sidebar-border p-2">
        <ThemeToggle />
        <button
          type="button"
          onClick={() => signOut()}
          class={cn(
            'mt-0.5 flex w-full items-center gap-2.5 rounded-md px-2.5 py-[7px] text-[13px] leading-snug text-muted-foreground transition-colors outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background',
          )}
          title="Sign out (forget the admin token)"
          aria-label="Sign out"
        >
          <Icon name="ph:sign-out" class="h-4 w-4 shrink-0" />
          <span class="truncate">Sign out</span>
        </button>
      </div>
    </div>
  );

  return (
    <div class="flex min-h-dvh w-full bg-background">
      <aside class="sticky top-0 hidden h-dvh shrink-0 sm:block">{sidebar()}</aside>

      <Show when={mobileOpen()}>
        <div class="fixed inset-0 z-[1200] bg-black/60 sm:hidden" onClick={() => setMobileOpen(false)} />
        <div class="fixed top-0 left-0 z-[1250] h-screen max-h-[100dvh] w-[min(85vw,180px)] sm:hidden">
          {sidebar()}
        </div>
      </Show>

      <div class="flex min-w-0 flex-1 flex-col">
        <header class="flex h-14 items-center gap-3 bg-background px-4 sm:hidden">
          <button
            type="button"
            class="flex size-9 items-center justify-center rounded-md text-foreground hover:bg-accent"
            aria-label="Open navigation"
            onClick={() => setMobileOpen(true)}
          >
            <Icon name="ph:list" class="size-6" />
          </button>
          <a href="/" class="flex min-w-0 items-center gap-2">
            <AppLogoMark class="h-7 w-7 text-foreground" />
            <span class="min-w-0 leading-tight">
              <span class="block truncate text-sm font-bold tracking-tight text-foreground">atomic-router</span>
              <span class="block truncate text-[10px] font-medium tracking-wider text-muted-foreground uppercase">
                AI/ML API
              </span>
            </span>
          </a>
        </header>
        <UpdateBanner />
        <main class="mx-auto w-full max-w-[1440px] flex-1 px-4 py-6 sm:px-6 lg:px-8">
          {props.children}
        </main>
      </div>
    </div>
  );
}
