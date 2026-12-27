import { Show, createSignal } from 'solid-js';
import { AppLogoMark, Button, Card, Copy, Icon, KitInput, Label } from '../uikit';
import { ApiError, checkToken, errorMessage } from '../lib/api';
import { signIn } from '../lib/auth';
import { DocsLink } from '../components/DocsLink';

export function Login() {
  const [value, setValue] = createSignal('');
  const [show, setShow] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);

  const submit = async (event?: SubmitEvent) => {
    event?.preventDefault();
    const candidate = value().trim();
    if (!candidate) {
      setError('Paste the admin token first.');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await checkToken(candidate);
      signIn(candidate);
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setError('That token was rejected (401 unauthorized). Check the contents of admin.token.');
      } else {
        setError(errorMessage(err));
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div class="relative flex min-h-dvh w-full items-center justify-center overflow-hidden bg-background px-4 py-10">
      <div
        class="pointer-events-none absolute -top-40 left-1/2 size-[640px] -translate-x-1/2 rounded-full bg-brand/10 blur-3xl dark:bg-brand/15"
        aria-hidden="true"
      />
      <div class="relative z-10 w-full max-w-md">
        <div class="mb-6 flex flex-col items-center gap-3 text-center">
          <div class="flex size-12 items-center justify-center rounded-xl border border-border bg-card">
            <AppLogoMark class="size-7 text-foreground" />
          </div>
          <div>
            <h1 class="text-2xl font-bold tracking-tight">atomic-router</h1>
            <p class="mt-1 text-sm font-medium text-foreground">AI/ML API admin console</p>
            <p class="mt-1 text-sm text-muted-foreground">
              Plugins, models, tools, settings and request records — all on this binary.
            </p>
          </div>
        </div>

        <Card class="p-6">
          <div class="mb-4 rounded-lg border border-brand/30 bg-brand/5 p-3">
            <div class="flex items-center gap-2 text-sm font-medium">
              <Icon name="ph:key" class="size-4 text-brand" />
              Read the admin token on this machine
            </div>
            <div class="mt-2 flex items-center justify-between gap-2 rounded-lg border border-border bg-background px-2.5 py-1.5">
              <code class="truncate font-mono text-xs">cat ~/.atomic-router/admin.token</code>
              <Copy value="cat ~/.atomic-router/admin.token" label="Copy command" />
            </div>
            <p class="mt-1.5 text-xs text-muted-foreground">
              Default path. If <code class="text-foreground">[paths] managed_dir</code> is custom, run{' '}
              <code class="text-foreground">atomic-router connect</code> — it prints the exact token path, the{' '}
              <code class="text-foreground">cat</code> command and the live admin UI URL.
            </p>
          </div>
          <form onSubmit={submit} class="flex flex-col gap-4">
            <div class="flex flex-col gap-1.5">
              <Label for="admin-token">Admin token</Label>
              <KitInput
                id="admin-token"
                color="outlined"
                size="auth"
                type={show() ? 'text' : 'password'}
                autocomplete="off"
                placeholder="64 hex characters from admin.token"
                value={value()}
                instant
                onValueChange={(next) => setValue(String(next))}
                inputClass="font-mono"
                onKeyDown={(event) => {
                  if (event.key === 'Enter') void submit();
                }}
                suffix={
                  <button
                    type="button"
                    class="flex items-center rounded-md p-1.5 text-muted-foreground outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus-ring/40"
                    aria-label={show() ? 'Hide token' : 'Show token'}
                    onClick={() => setShow((v) => !v)}
                  >
                    <Icon name={show() ? 'ph:eye-slash' : 'ph:eye'} class="size-4" />
                  </button>
                }
              />
            </div>
            <Show when={error()}>
              <div
                role="alert"
                class="flex items-start gap-2 rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-sm text-destructive"
              >
                <Icon name="ph:warning" class="mt-0.5 size-4" />
                <span class="break-words">{error()}</span>
              </div>
            </Show>
            <Button type="submit" size="auth" loading={busy()}>
              Sign in
            </Button>
          </form>
        </Card>

        <div class="mt-4 rounded-xl border border-dashed border-border bg-muted/30 p-4 text-sm">
          <div class="flex items-center gap-2 font-medium">
            <Icon name="ph:key" class="size-4 text-brand" />
            First run?
          </div>
          <p class="mt-1.5 text-muted-foreground">
            On first boot the router writes a 64-character admin token to{' '}
            <code class="text-foreground">&lt;managed_dir&gt;/admin.token</code> — by default{' '}
            <code class="text-foreground">~/.atomic-router/admin.token</code>. Run{' '}
            <code class="text-foreground">atomic-router connect</code> in a terminal to print the live
            URLs, the exact token path and the <code class="text-foreground">cat</code> command; rotate it
            with <code class="text-foreground">atomic-router rotate-admin-token</code>.{' '}
            <DocsLink to="adminTokenRotation">Token path &amp; rotation →</DocsLink>{' '}
            <DocsLink to="listeners">Listeners &amp; URLs →</DocsLink>
          </p>
          <p class="mt-2 text-xs text-muted-foreground">
            The token stays in this browser's localStorage and is sent as{' '}
            <code class="text-foreground">Authorization: Bearer &lt;token&gt;</code>; a 401 returns
            here. After signing in, open <span class="font-medium text-foreground">Connect</span> for
            copy-paste client setup (Claude Code, Codex, Cursor, OpenCode, Hermes, Pi, Freehand, OpenAI SDK,
            MCP).
          </p>
        </div>
      </div>
    </div>
  );
}
