import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { createServer } from "vite";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const webRoot = path.resolve(scriptDir, "..");

function buildHarnessHtml(entryPath) {
  return `<!doctype html>
<html lang="ko">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
</head>
<body class="m-0 bg-[var(--bg)] text-[var(--fg)]">
  <div id="root"></div>
  <script type="module" src="/@fs${entryPath}"></script>
</body>
</html>`;
}

const HARNESS_ENTRY = `import "@/index.css";
import "@/touch-targets.css";
import React from "react";
import { createRoot } from "react-dom/client";
import { FileViewer } from "@/components/ui/file-viewer";
import { MediaLightbox } from "@/components/ui/media-lightbox";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useLocaleStore } from "@/stores/locale";
import { useThemeStore } from "@/stores/theme";

const params = new URLSearchParams(window.location.search);
const mode = params.get("mode") ?? "lightbox";
const themeParam = params.get("theme") === "dark" ? "dark" : "light";
const shareParam = params.get("share") !== "0";

document.documentElement.setAttribute("data-theme", themeParam);
document.documentElement.classList.toggle("dark", themeParam === "dark");
useThemeStore.setState({ preference: themeParam });
useLocaleStore.setState({ language: "ko" });

const sampleSvg =
  "data:image/svg+xml;charset=utf-8," +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600">' +
      '<rect width="800" height="600" fill="rgb(45,49,56)"/>' +
      '<rect x="80" y="80" width="640" height="440" rx="16" fill="rgb(79,86,98)"/>' +
      '<circle cx="400" cy="300" r="120" fill="rgb(199,203,210)"/>' +
    "</svg>",
  );

const galleryItems = [
  {
    index: 0,
    path: "assets/7-7-very-long-filename.png",
    name: "7-7-very-long-filename.png",
    sizeBytes: 24576,
    etag: '"e1"',
    viewerKind: "image" as const,
    mimeType: "image/png",
    isExecutable: false,
    previewable: true,
    maxPreviewBytes: 20 * 1024 * 1024,
  },
  {
    index: 1,
    path: "assets/7-9.png",
    name: "7-9.png",
    sizeBytes: 18432,
    etag: '"e2"',
    viewerKind: "image" as const,
    mimeType: "image/png",
    isExecutable: false,
    previewable: true,
    maxPreviewBytes: 20 * 1024 * 1024,
  },
];

const lightboxItems = [
  {
    id: "1",
    src: sampleSvg,
    name: "very-long-report-filename-2026.png",
    downloadName: "very-long-report-filename-2026.png",
    mediaKind: "image" as const,
    mimeType: "image/png",
  },
  {
    id: "2",
    src: sampleSvg,
    name: "second-capture.png",
    downloadName: "second-capture.png",
    mediaKind: "image" as const,
    mimeType: "image/png",
  },
];

const htmlMeta = {
  exists: true,
  path: "docs/report.html",
  name: "report.html",
  sizeBytes: 64,
  etag: '"eh1"',
  viewerKind: "html" as const,
  mimeType: "text/html",
  isExecutable: false,
  previewable: true,
  maxPreviewBytes: 1024 * 1024,
};

function Harness() {
  if (mode === "gallery") {
    return (
      <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg)] text-[var(--fg)]">
        <FileViewer
          status="idle"
          galleryItems={galleryItems}
          galleryViewMode="grid"
          onGalleryViewModeChange={() => {}}
          onSelectGalleryItem={() => {}}
        />
      </div>
    );
  }
  if (mode === "html") {
    return (
      <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg)] text-[var(--fg)]">
        <FileViewer
          status="ready"
          theme={themeParam}
          meta={htmlMeta}
          previewMarkup="<h1>Report</h1><p>Sandboxed contrast check</p>"
          textContent="<h1>Report</h1>"
        />
      </div>
    );
  }
  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg)] text-[var(--fg)]">
      <MediaLightbox
        items={lightboxItems}
        index={0}
        open
        allowDownload
        allowShare={shareParam}
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />
    </div>
  );
}

createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <TooltipProvider delayDuration={300}>
      <Harness />
    </TooltipProvider>
  </React.StrictMode>,
);
`;

function measurePlugin(entryPath) {
  const htmlContent = buildHarnessHtml(entryPath);
  return {
    name: "measure-file-viewer-virtual",
    configureServer(server) {
      server.middlewares.use("/__measure-file-viewer.html", async (_req, res) => {
        const html = await server.transformIndexHtml("/__measure-file-viewer.html", htmlContent);
        res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        res.end(html);
      });
    },
  };
}

function intersectArea(a, b) {
  const x = Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left));
  const y = Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
  return x * y;
}

const VIEWPORTS = [
  { label: "desktop-900x640", width: 900, height: 640, compact: false },
  { label: "desktop-1280x800", width: 1280, height: 800, compact: false },
  { label: "mobile-390x844", width: 390, height: 844, compact: true },
];
const THEMES = ["light", "dark"];

async function main() {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "af-fv-measure-"));
  const entryPath = path.join(tmpDir, "measure-entry.tsx");
  fs.writeFileSync(entryPath, HARNESS_ENTRY, "utf8");

  const viteServer = await createServer({
    root: webRoot,
    configFile: false,
    logLevel: "error",
    plugins: [react(), tailwindcss(), measurePlugin(entryPath)],
    resolve: {
      alias: { "@": path.join(webRoot, "src") },
    },
    server: {
      host: "127.0.0.1",
      port: 0,
      strictPort: false,
      fs: {
        allow: [path.resolve(webRoot, "../.."), tmpDir],
      },
    },
  });

  await viteServer.listen();
  const addr = viteServer.httpServer.address();
  const port = typeof addr === "object" && addr ? addr.port : 0;
  const baseUrl = `http://127.0.0.1:${port}/__measure-file-viewer.html`;

  const browser = await chromium.launch({ headless: true });
  const results = [];
  const failures = [];

  try {
    for (const vp of VIEWPORTS) {
      for (const theme of THEMES) {
        const galleryPage = await browser.newPage({
          viewport: { width: vp.width, height: vp.height },
        });
        await galleryPage.goto(`${baseUrl}?mode=gallery&theme=${theme}`, {
          waitUntil: "networkidle",
        });
        await galleryPage.waitForSelector('[data-testid="file-viewer-media-grid"]');
        const galleryMetrics = await galleryPage.evaluate(() => {
          const tiles = [...document.querySelectorAll('[data-testid="gallery-grid-tile"]')].map(
            (el) => {
              const r = el.getBoundingClientRect();
              return {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
                width: r.width,
                height: r.height,
              };
            },
          );
          const viewerBg = window.getComputedStyle(
            document.querySelector('[data-testid="file-viewer"]'),
          ).backgroundColor;
          return {
            overflowX: document.documentElement.scrollWidth - window.innerWidth,
            tiles,
            viewerBg,
          };
        });
        await galleryPage.close();

        const htmlPage = await browser.newPage({
          viewport: { width: vp.width, height: vp.height },
        });
        await htmlPage.goto(`${baseUrl}?mode=html&theme=${theme}`, {
          waitUntil: "networkidle",
        });
        await htmlPage.waitForSelector('[data-testid="file-viewer-html-iframe"]');
        const htmlColorSchemeOk = await htmlPage.evaluate((expectedTheme) => {
          const iframe = document.querySelector('[data-testid="file-viewer-html-iframe"]');
          const srcDoc = iframe?.getAttribute("srcdoc") ?? "";
          return srcDoc.includes(`color-scheme:${expectedTheme}`);
        }, theme);
        await htmlPage.close();
        if (!htmlColorSchemeOk) {
          failures.push(`${vp.label}/${theme}: HTML srcDoc missing color-scheme:${theme}`);
        }

        const lbPage = await browser.newPage({
          viewport: { width: vp.width, height: vp.height },
        });
        await lbPage.goto(`${baseUrl}?mode=lightbox&theme=${theme}&share=1`, {
          waitUntil: "networkidle",
        });
        await lbPage.waitForSelector('[data-testid="media-lightbox-dialog"]');
        await lbPage.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

        const metrics = await lbPage.evaluate(() => {
          const rectOf = (sel) => {
            const el = document.querySelector(sel);
            if (!el) return null;
            const style = window.getComputedStyle(el);
            if (style.display === "none" || style.visibility === "hidden") return null;
            const r = el.getBoundingClientRect();
            return {
              left: r.left,
              top: r.top,
              right: r.right,
              bottom: r.bottom,
              width: r.width,
              height: r.height,
            };
          };
          const scrimEl = document.querySelector('[data-testid="media-lightbox-scrim"]');
          const scrimStyle = scrimEl ? window.getComputedStyle(scrimEl) : null;
          const dialogEl = document.querySelector('[data-testid="media-lightbox-dialog"]');
          return {
            overflowX: document.documentElement.scrollWidth - window.innerWidth,
            scrimFilter: scrimStyle?.backdropFilter ?? "none",
            scrimBg: scrimStyle?.backgroundColor ?? "",
            dialogBg: dialogEl ? window.getComputedStyle(dialogEl).backgroundColor : "",
            scrim: rectOf('[data-testid="media-lightbox-scrim"]'),
            dialog: rectOf('[data-testid="media-lightbox-dialog"]'),
            title: rectOf('[data-testid="lightbox-title"]'),
            shareBtn: rectOf('[data-testid="lightbox-share"]'),
            downloadBtn: rectOf('[data-testid="lightbox-download"]'),
            closeBtn: rectOf('[data-testid="lightbox-close"]'),
            prevBtn: rectOf('[data-testid="lightbox-prev"]'),
            nextBtn: rectOf('[data-testid="lightbox-next"]'),
            stage: rectOf('[data-testid="media-lightbox-stage"]'),
            footer: rectOf('[data-testid="media-lightbox-footer"]'),
          };
        });
        await lbPage.close();

        const pairs = [
          ["title", "shareBtn"],
          ["title", "downloadBtn"],
          ["title", "closeBtn"],
          ["shareBtn", "downloadBtn"],
          ["shareBtn", "closeBtn"],
          ["downloadBtn", "closeBtn"],
          ["prevBtn", "stage"],
          ["nextBtn", "stage"],
          ["prevBtn", "nextBtn"],
          ["stage", "footer"],
          ["title", "stage"],
        ];
        let maxOverlap = 0;
        for (const [kA, kB] of pairs) {
          const a = metrics[kA];
          const b = metrics[kB];
          if (!a || !b) continue;
          const area = intersectArea(a, b);
          if (area > maxOverlap) maxOverlap = area;
          if (area > 0) {
            failures.push(
              `${vp.label}/${theme}: overlap between ${kA} and ${kB} = ${area.toFixed(2)}px²`,
            );
          }
        }

        if (!metrics.downloadBtn) {
          failures.push(`${vp.label}/${theme}: download button missing/hidden`);
        }

        const scrimCovers = Boolean(
          metrics.scrim &&
            Math.abs(metrics.scrim.left) <= 0.5 &&
            Math.abs(metrics.scrim.top) <= 0.5 &&
            Math.abs(metrics.scrim.width - vp.width) <= 0.5 &&
            Math.abs(metrics.scrim.height - vp.height) <= 0.5,
        );
        if (!scrimCovers) {
          failures.push(`${vp.label}/${theme}: scrim does not cover 100% viewport`);
        }

        if (metrics.scrimFilter !== "none") {
          failures.push(`${vp.label}/${theme}: scrim backdropFilter=${metrics.scrimFilter} != none`);
        }

        const centerErrX = metrics.dialog
          ? Math.abs((metrics.dialog.left + metrics.dialog.right) / 2 - vp.width / 2)
          : 999;
        const centerErrY = metrics.dialog
          ? Math.abs((metrics.dialog.top + metrics.dialog.bottom) / 2 - vp.height / 2)
          : 999;
        if (centerErrX > 1.5 || centerErrY > 1.5) {
          failures.push(
            `${vp.label}/${theme}: centering error x=${centerErrX.toFixed(2)}px y=${centerErrY.toFixed(2)}px > 1.5px`,
          );
        }

        if (metrics.overflowX > 0 || galleryMetrics.overflowX > 0) {
          failures.push(
            `${vp.label}/${theme}: horizontal overflow lb=${metrics.overflowX}px gallery=${galleryMetrics.overflowX}px`,
          );
        }

        let tileOverlap = 0;
        let tileWidthDiff = 0;
        if (galleryMetrics.tiles.length === 2) {
          tileOverlap = intersectArea(galleryMetrics.tiles[0], galleryMetrics.tiles[1]);
          tileWidthDiff = Math.abs(
            galleryMetrics.tiles[0].width - galleryMetrics.tiles[1].width,
          );
          if (tileOverlap > 0) {
            failures.push(`${vp.label}/${theme}: grid tile overlap = ${tileOverlap.toFixed(2)}px²`);
          }
          if (tileWidthDiff > 1) {
            failures.push(
              `${vp.label}/${theme}: grid tile width diff = ${tileWidthDiff.toFixed(2)}px`,
            );
          }
        }

        results.push({
          viewport: vp.label,
          theme,
          overflowX: Math.max(metrics.overflowX, galleryMetrics.overflowX),
          scrimFull: scrimCovers,
          blurNone: metrics.scrimFilter === "none",
          maxOverlap: Number(maxOverlap.toFixed(2)),
          centerErrX: Number(centerErrX.toFixed(2)),
          centerErrY: Number(centerErrY.toFixed(2)),
          tileOverlap: Number(tileOverlap.toFixed(2)),
          tileWidthDiff: Number(tileWidthDiff.toFixed(2)),
          viewerBg: galleryMetrics.viewerBg,
          dialogBg: metrics.dialogBg,
          scrimBg: metrics.scrimBg,
        });
      }
    }
  } finally {
    await browser.close();
    await viteServer.close();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  console.log(
    "| Viewport | Theme | Overflow X | Scrim 100% | Blur None | Max Overlap | Center Err (X/Y) | Grid Overlap | Grid ΔW | viewerBg / dialogBg / scrimBg |",
  );
  console.log("|---|---|---:|---:|---:|---:|---:|---:|---:|---|");
  for (const r of results) {
    console.log(
      `| ${r.viewport} | ${r.theme} | ${r.overflowX}px | ${r.scrimFull ? "PASS" : "FAIL"} | ${r.blurNone ? "PASS" : "FAIL"} | ${r.maxOverlap}px² | ${r.centerErrX}/${r.centerErrY}px | ${r.tileOverlap}px² | ${r.tileWidthDiff}px | ${r.viewerBg} / ${r.dialogBg} / ${r.scrimBg} |`,
    );
  }

  if (failures.length > 0) {
    console.error("\nLayout measurement failures:");
    for (const f of failures) console.error(`- ${f}`);
    process.exit(1);
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
