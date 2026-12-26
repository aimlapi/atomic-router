import { createSignal } from 'solid-js';

// Theme store shared by the kit ThemeToggle and the app. The pre-paint boot script in
// index.html reads the same localStorage key before first paint.
export type Theme = 'light' | 'dark';

export const THEME_STORAGE_KEY = 'atomic-router.theme';

function current(): Theme {
  if (typeof document === 'undefined') return 'light';
  return document.documentElement.classList.contains('dark') ? 'dark' : 'light';
}

function createThemeStore(storageKey = THEME_STORAGE_KEY) {
  const [theme, setTheme] = createSignal<Theme>(current());

  const setThemeMode = (next: Theme) => {
    const root = document.documentElement;
    root.classList.add('theme-transition');
    root.classList.toggle('dark', next === 'dark');
    try {
      localStorage.setItem(storageKey, next);
    } catch {
      /* ignore */
    }
    setTheme(next);
    window.setTimeout(() => root.classList.remove('theme-transition'), 300);
  };

  const toggleTheme = () => setThemeMode(theme() === 'dark' ? 'light' : 'dark');

  return { theme, setThemeMode, toggleTheme };
}

export const { theme, setThemeMode, toggleTheme } = createThemeStore();
