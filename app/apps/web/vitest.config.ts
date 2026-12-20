import { resolve } from "node:path";
import { defineProject } from "vitest/config";

export default defineProject({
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
    environment: "jsdom",
    include: ["test/**/*.test.{ts,tsx}"],
    setupFiles: ["./test/setup.ts"],
    // Rendering and typing through jsdom slows down a lot on a busy machine.
    testTimeout: 15_000,
  },
});
