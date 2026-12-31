import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { Plugin } from "vite";

const VIRTUAL_ID = "virtual:web-third-party-notices";
const RESOLVED_VIRTUAL_ID = `\0${VIRTUAL_ID}`;

export function webThirdPartyNoticesPlugin(webRoot = import.meta.dirname): Plugin {
  const noticesPath = resolve(webRoot, "../../THIRD_PARTY_NOTICES.txt");
  return {
    name: "web-third-party-notices",
    resolveId(id) {
      if (id === VIRTUAL_ID) return RESOLVED_VIRTUAL_ID;
      return null;
    },
    load(id) {
      if (id !== RESOLVED_VIRTUAL_ID) return null;
      const content = existsSync(noticesPath) ? readFileSync(noticesPath, "utf8") : null;
      return `export const bundledNoticesText = ${JSON.stringify(content)};`;
    },
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const pathname = (req.url ?? "").split("?", 1)[0];
        if (pathname !== "/THIRD_PARTY_NOTICES.txt") {
          next();
          return;
        }
        if (req.method !== "GET" && req.method !== "HEAD") {
          res.statusCode = 405;
          res.end();
          return;
        }
        if (!existsSync(noticesPath)) {
          res.statusCode = 404;
          res.setHeader("Content-Type", "text/plain; charset=utf-8");
          res.end("Not found");
          return;
        }
        const content = readFileSync(noticesPath, "utf8");
        res.statusCode = 200;
        res.setHeader("Content-Type", "text/plain; charset=utf-8");
        res.setHeader("Cache-Control", "no-cache");
        res.setHeader("X-Content-Type-Options", "nosniff");
        if (req.method === "HEAD") {
          res.end();
          return;
        }
        res.end(content);
      });
    },
    generateBundle() {
      if (!existsSync(noticesPath)) return;
      this.emitFile({
        type: "asset",
        fileName: "THIRD_PARTY_NOTICES.txt",
        source: readFileSync(noticesPath, "utf8"),
      });
    },
  };
}
