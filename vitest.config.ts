import path from 'node:path';
import solid from 'vite-plugin-solid';
import { defineConfig } from 'vitest/config';

// The `development`/`browser` resolve conditions force solid-js to its
// client build; Vitest would otherwise pick the SSR build under happy-dom.
export default defineConfig({
  plugins: [solid()],
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src'),
    },
    conditions: ['development', 'browser'],
  },
  test: {
    environment: 'happy-dom',
    globals: false,
    include: ['src/**/*.test.{ts,tsx}', 'scripts/**/*.test.ts'],
    setupFiles: ['./test-setup.ts'],
    deps: {
      optimizer: {
        client: {
          include: ['solid-js'],
        },
      },
    },
    coverage: {
      provider: 'v8',
      reporter: ['text', 'html'],
      include: ['src/**/*.{ts,tsx}'],
      exclude: [
        'src/**/*.test.{ts,tsx}',
        'src/test-utils.tsx',
        'src/types/**',
        'src/i18n/countries-*.ts',
        'src/index.tsx',
      ],
    },
  },
});
