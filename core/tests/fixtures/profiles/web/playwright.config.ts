import { defineConfig, devices } from "@playwright/test"

const outputDir = process.env.TMPDIR ? `${process.env.TMPDIR}/fixture-web-playwright` : "test-results"

export default defineConfig({
  testDir: "./e2e",
  outputDir,
  fullyParallel: true,
  use: {
    baseURL: "http://127.0.0.1:5173"
  },
  webServer: {
    command: "node ./node_modules/vite/bin/vite.js build && node ./node_modules/vite/bin/vite.js preview --host 127.0.0.1 --strictPort",
    url: "http://127.0.0.1:5173",
    reuseExistingServer: false
  },
  projects: [
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        launchOptions: {
          args: [
            "--no-sandbox",
            "--disable-setuid-sandbox",
            "--disable-dev-shm-usage",
            "--disable-gpu",
            "--single-process"
          ]
        }
      }
    }
  ]
})
