import { defineConfig } from 'vitest/config';
import Icons from 'unplugin-icons/vite';
import solid from 'vite-plugin-solid';

// Pure-helper unit tests (node) plus jsdom component tests marked with
// `// @vitest-environment jsdom` in the file header.
export default defineConfig({
  plugins: [solid(), Icons({ compiler: 'solid', autoInstall: false })],
  resolve: { conditions: ['development', 'browser'] },
  test: {
    environment: 'node',
    include: ['src/**/*.test.{ts,tsx}'],
  },
});
