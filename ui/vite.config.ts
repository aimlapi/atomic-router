import tailwindcss from '@tailwindcss/vite';
import Icons from 'unplugin-icons/vite';
import { defineConfig } from 'vite';
import solid from 'vite-plugin-solid';

// The SPA is embedded into the Rust binary from `ui/dist` (crate `admin-ui`).
// Dev: `npm run dev` proxies `/api` to the local admin listener (127.0.0.1:8789),
// which needs no CORS since the SPA fetches same-origin paths.
export default defineConfig({
  plugins: [solid(), tailwindcss(), Icons({ compiler: 'solid', autoInstall: false })],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    sourcemap: false,
  },
  server: {
    proxy: {
      '/api': 'http://127.0.0.1:8789',
    },
  },
});
