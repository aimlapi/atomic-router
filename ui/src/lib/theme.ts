import { createSignal } from 'solid-js';

type Theme = 'light' | 'dark';

function current(): Theme {
  return document.documentElement.classList.contains('dark') ? 'dark' : 'light';
}

const [theme, setTheme] = createSignal<Theme>(current());

export { theme };

export function setThemeMode(next: Theme) {
  const root = document.documentElement;
  root.classList.add('theme-transition');
  root.classList.toggle('dark', next === 'dark');
  try {
    localStorage.setItem('atomic-router.theme', next);
  } catch {
    /* ignore */
  }
  setTheme(next);
  window.setTimeout(() => root.classList.remove('theme-transition'), 300);
}

export function toggleTheme() {
  setThemeMode(theme() === 'dark' ? 'light' : 'dark');
}
