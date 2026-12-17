import { existsSync } from 'node:fs';
import { defineConfig, chromium } from '@playwright/test';

const fallback = !existsSync(chromium.executablePath()) && existsSync('/usr/bin/chromium')
  ? '/usr/bin/chromium' : undefined;

export default defineConfig({
  testDir: 'tests',
  testMatch: '*.spec.js',
  workers: 2,
  use: {
    baseURL: 'http://127.0.0.1:4173/sweep/',
    launchOptions: { executablePath: process.env.CHROMIUM_PATH || fallback },
  },
  webServer: {
    command: 'node tests/serve.mjs',
    url: 'http://127.0.0.1:4173/sweep/',
  },
});
