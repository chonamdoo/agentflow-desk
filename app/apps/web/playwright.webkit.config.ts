import { defineConfig } from "@playwright/test";
import base from "./playwright.config";

export default defineConfig({
  ...base,
  testMatch: "**/room-live-send.spec.ts",
  grep: /bot stop retries in place after gateway 503 at (320x320|390x844|1440x900)$/,
  use: {
    browserName: "webkit",
    viewport: { width: 1440, height: 900 },
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [{ name: "webkit" }],
});
