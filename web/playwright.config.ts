import { defineConfig } from '@playwright/test'

const baseURL = 'http://127.0.0.1:5189'

export default defineConfig({
  testDir: 'tests',
  use: { baseURL, channel: process.env.ORCH_TEST_BROWSER, reducedMotion: 'reduce' },
  webServer: {
    command: 'node node_modules/vite/bin/vite.js --mode mock --strictPort --port 5189',
    url: baseURL,
  },
  expect: { timeout: 5000 },
  timeout: 20000,
})
