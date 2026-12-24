import { createSignal } from 'solid-js';

export const TOKEN_KEY = 'atomic-router.admin-token';

function readStoredToken(): string | null {
  try {
    const value = localStorage.getItem(TOKEN_KEY);
    return value && value.trim() ? value.trim() : null;
  } catch {
    return null;
  }
}

const [token, setToken] = createSignal<string | null>(readStoredToken());

export { token };

export function signIn(value: string) {
  const clean = value.trim();
  try {
    localStorage.setItem(TOKEN_KEY, clean);
  } catch {
    /* storage unavailable — session-only token still works */
  }
  setToken(clean);
}

export function signOut() {
  try {
    localStorage.removeItem(TOKEN_KEY);
  } catch {
    /* ignore */
  }
  setToken(null);
}
