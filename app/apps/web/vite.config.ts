import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin, type ProxyOptions } from "vite";
import {
  BUILD_STAMP_FILENAME,
  computeWebBuildHash,
  verifyWebDist,
  writeWebBuildStamp,
} from "./e2e/support/build-stamp";
import { webThirdPartyNoticesPlugin } from "./vite-notices-plugin";

const serverUrl = process.env.CODEDEN_SERVER_URL ?? "http://127.0.0.1:4318";
const devHome = process.env.CODEDEN_HOME ?? resolve(import.meta.dirname, "../../.codeden-dev");
const rawDevPort = process.env.VITE_PORT?.trim() ?? "";
const parsedDevPort = /^\d+$/.test(rawDevPort) ? Number(rawDevPort) : Number.NaN;
const devPort =
  Number.isInteger(parsedDevPort) && parsedDevPort >= 1 && parsedDevPort <= 65535
    ? parsedDevPort
    : 5173;

/** Dev token written by the dev server; read per request so a fresh install just works. */
function devToken(): string {
  try {
    return readFileSync(resolve(devHome, "install-token"), "utf8").trim();
  } catch {
    return "";
  }
}

const withToken: ProxyOptions["configure"] = (proxy) => {
  proxy.on("proxyReq", (req) => req.setHeader("authorization", `Bearer ${devToken()}`));
  proxy.on("proxyReqWs", (req) => req.setHeader("authorization", `Bearer ${devToken()}`));
};

function e2eBuildStampPlugin(): Plugin {
  const webRoot = import.meta.dirname;
  const repoRoot = resolve(webRoot, "../../..");
  const defaultDistDir = resolve(webRoot, "dist");
  const stampPath = resolve(webRoot, BUILD_STAMP_FILENAME);
  let resolvedOutDir = defaultDistDir;
  let pendingHash: string | null = null;
  return {
    name: "e2e-build-stamp",
    apply: "build",
    configResolved(config) {
      resolvedOutDir = resolve(config.root, config.build.outDir);
    },
    buildStart() {
      if (resolvedOutDir !== defaultDistDir) {
        pendingHash = null;
        return;
      }
      try {
        pendingHash = computeWebBuildHash(repoRoot, { env: process.env });
      } catch {
        pendingHash = null;
      }
    },
    closeBundle(error?: Error) {
      const hash = pendingHash;
      pendingHash = null;
      if (error || !hash || resolvedOutDir !== defaultDistDir) {
        return;
      }
      try {
        if (verifyWebDist(resolvedOutDir).ok) {
          writeWebBuildStamp(stampPath, hash);
        }
      } catch (writeError) {
        const message = writeError instanceof Error ? writeError.message : String(writeError);
        process.stderr.write(`[e2e-build-stamp] skipped stamp write: ${message}\n`);
      }
    },
  };
}

export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
    webThirdPartyNoticesPlugin(import.meta.dirname),
    e2eBuildStampPlugin(),
  ],
  resolve: {
    alias: { "@": resolve(import.meta.dirname, "src") },
  },
  server: {
    fs: {
      allow: [
        resolve(import.meta.dirname, "../.."),
        resolve(import.meta.dirname, "../../../design/ui/agentflow/assets/profiles"),
      ],
    },
    port: devPort,
    strictPort: true,
    proxy: {
      "/api": { target: serverUrl, changeOrigin: true, configure: withToken },
      "/runner/status": { target: serverUrl, changeOrigin: true, configure: withToken },
      "/.well-known/afdesk/environment": { target: serverUrl, changeOrigin: true },
      "/ws": { target: serverUrl, ws: true, changeOrigin: true, configure: withToken },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    // Pages and heavy panels load on demand (apps/web/README.md), so every chunk a first load
    // needs is well under Vite's 500 kB. The two that aren't are single syntax grammars (Emacs
    // Lisp, C++, about 790 kB each) fetched only to highlight a code block in that language;
    // they can't be split, so the limit sits just above them instead of warning on every build.
    chunkSizeWarningLimit: 850,
    rolldownOptions: {
      output: {
        codeSplitting: {
          // Icons in one chunk: split by page they'd be dozens of tiny requests on a first load,
          // which costs a phone on plain http over the LAN or a VPN more than the bytes.
          groups: [
            {
              name: "icons",
              test: /[\\/]lucide-react[\\/]/,
              includeDependenciesRecursively: false,
            },
          ],
        },
      },
    },
  },
});
