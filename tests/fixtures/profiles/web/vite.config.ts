import { configDefaults, defineConfig } from "vitest/config"
import react from "@vitejs/plugin-react"

const outDir = process.env.TMPDIR ? `${process.env.TMPDIR}/fixture-web-dist` : "dist"
const cacheDir = process.env.TMPDIR ? `${process.env.TMPDIR}/fixture-web-vite-cache` : "node_modules/.vite"

export default defineConfig({
  cacheDir,
  plugins: [react()],
  build: {
    outDir,
    emptyOutDir: true
  },
  server: {
    port: 5173
  },
  preview: {
    port: 5173
  },
  test: {
    environment: "jsdom",
    pool: "threads",
    fileParallelism: false,
    exclude: [...configDefaults.exclude, "**/e2e/**"]
  }
})
