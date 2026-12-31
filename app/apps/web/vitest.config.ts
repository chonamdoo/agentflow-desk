import { resolve } from "node:path";
import { configDefaults, defineConfig } from "vitest/config";
import { webThirdPartyNoticesPlugin } from "./vite-notices-plugin";

const DOM_TS_TESTS = [
  "test/attention.test.ts",
  "test/bot-archive-api.test.ts",
  "test/bot-conversation-send.test.ts",
  "test/bot-drafts-scope.test.ts",
  "test/bot-outbound-send.test.ts",
  "test/composer-attachments.test.ts",
  "test/cross-device-session-continuity.test.ts",
  "test/decision-card-hostile-fixtures.test.ts",
  "test/factory-lanes.test.ts",
  "test/features.test.ts",
  "test/handoff.test.ts",
  "test/layout-terminal-removal.test.ts",
  "test/new-session-logic.test.ts",
  "test/personal-draft-style.test.ts",
  "test/property-client.test.ts",
  "test/provider-binding-http.test.ts",
  "test/read-aloud.test.ts",
  "test/real-client.test.ts",
  "test/realtime-inbox.test.ts",
  "test/realtime.test.ts",
  "test/review.test.ts",
  "test/schedule.test.ts",
  "test/session-limits-realtime.test.ts",
  "test/session-start-identity.test.ts",
  "test/snapshot-inbox.test.ts",
  "test/update-source.test.ts",
];

export default defineConfig({
  plugins: [webThirdPartyNoticesPlugin(import.meta.dirname)],
  resolve: { alias: { "@": resolve(import.meta.dirname, "src") } },
  server: {
    fs: {
      allow: [
        resolve(import.meta.dirname, "../.."),
        resolve(import.meta.dirname, "../../../design/ui/agentflow/assets/profiles"),
      ],
    },
  },
  test: {
    name: "@codeden/web",
    // Rendering and typing through jsdom slows down a lot on a busy machine.
    testTimeout: 15_000,
    projects: [
      {
        extends: true,
        test: {
          name: "@codeden/web:dom",
          environment: "jsdom",
          include: ["test/**/*.test.tsx", ...DOM_TS_TESTS],
          setupFiles: ["./test/setup.ts"],
        },
      },
      {
        extends: true,
        test: {
          name: "@codeden/web:node",
          environment: "node",
          include: ["test/**/*.test.ts"],
          exclude: [...configDefaults.exclude, ...DOM_TS_TESTS],
          setupFiles: [],
        },
      },
    ],
  },
});
