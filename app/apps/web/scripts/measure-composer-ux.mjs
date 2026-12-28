import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { chromium } from "@playwright/test";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { createServer } from "vite";

const webRoot = resolve(import.meta.dirname, "..");
const tempDir = mkdtempSync(resolve(webRoot, ".composer-measure-"));

const entryHtml = `<!doctype html>
<html lang="ko" data-theme="light">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>Composer UX Layout Measure</title>
  </head>
  <body style="margin:0;padding:16px;background:var(--bg);color:var(--fg);">
    <div id="root"></div>
    <script type="module" src="./main.tsx"></script>
  </body>
</html>`;

const entryTsx = `
import React, { useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import "${webRoot}/src/index.css";
import { AttachmentStrip } from "${webRoot}/src/components/composer/attachments";
import { ComposerFrame, ComposerToolbar } from "${webRoot}/src/components/composer/composer-frame";
import {
  type ComposerDocHistory,
  type ComposerDocument,
  createDocHistory,
  insertFilesAtBoundary,
  pushDocHistory,
  redoDocHistory,
  removeAttachmentAtomic,
  serializeSegments,
  undoDocHistory,
} from "${webRoot}/src/components/composer/composer-document";
import {
  canCycleEffort,
  createEffortCycleGuard,
  getEffortShortcutLabel,
  isExactShiftArrowUp,
  nextEffortLevel,
} from "${webRoot}/src/components/composer/effort-shortcut";
import { ComposerInlineEditor } from "${webRoot}/src/components/composer/inline-chip-editor";
import { ComposerEffortKeycap } from "${webRoot}/src/components/ui/composer-inline-chip";
import { useLocaleStore } from "${webRoot}/src/stores/locale";

useLocaleStore.setState({ language: "ko" });

const tinyPng = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

function mkImg(id: string, name: string) {
  return {
    id,
    type: "image" as const,
    name,
    mediaType: "image/png" as const,
    data: tinyPng.slice(tinyPng.indexOf(",") + 1),
    previewUrl: tinyPng,
  };
}

function Harness() {
  const params = new URLSearchParams(window.location.search);
  const mode = params.get("mode") ?? "measure";
  const theme = params.get("theme") ?? "light";
  const mac = params.get("os") !== "windows";
  const initCount = Number(params.get("count") ?? "4");
  const surface = params.get("surface") ?? "thread";
  const stripWidth = Number(params.get("stripWidth") ?? "0");
  document.documentElement.dataset.theme = theme;
  document.documentElement.classList.toggle("dark", theme === "dark");

  const initAttachments =
    mode === "measure"
      ? [
          ...(initCount >= 1 ? [mkImg("a", "first-image.png")] : []),
          ...(initCount >= 2 ? [mkImg("b", "second-image.png")] : []),
          ...(initCount >= 3 ? [mkImg("c", "third-image.png")] : []),
          ...(initCount >= 4 ? [mkImg("d", "fourth-image.png")] : []),
        ]
      : [];
  const initBase: ComposerDocument =
    mode === "measure"
      ? insertFilesAtBoundary(
          { segments: [{ kind: "text", text: "왼쪽오른쪽" }], attachments: [], selection: { anchor: 2, focus: 2 } },
          initAttachments,
          2,
        ).doc
      : mode === "drop"
        ? { segments: [{ kind: "text", text: "왼쪽오른쪽" }], attachments: [], selection: { anchor: 2, focus: 2 } }
        : { segments: [], attachments: [], selection: { anchor: 0, focus: 0 } };

  const [doc, setDoc] = useState<ComposerDocument>(initBase);
  const historyRef = useRef<ComposerDocHistory>(createDocHistory());
  const [effort, setEffort] = useState<"low" | "medium" | "high">("low");
  const [effortChanges, setEffortChanges] = useState(0);
  const guardRef = useRef(createEffortCycleGuard(surface));
  const [rejectedNotice, setRejectedNotice] = useState("");
  const levels = ["low", "medium", "high"] as const;
  const keycapLabel = getEffortShortcutLabel({ mac });

  const applyDoc = (next: ComposerDocument, recordHistory: boolean) => {
    if (recordHistory) historyRef.current = pushDocHistory(historyRef.current, doc);
    setDoc(next);
  };

  const handleDropFiles = (files: File[], boundary: number) => {
    const incoming = files.map((file, idx) => {
      const id = "drop-" + Date.now() + "-" + idx + "-" + Math.random().toString(36).slice(2, 6);
      if (file.type.startsWith("image/")) {
        return mkImg(id, file.name);
      }
      return {
        id,
        type: "file" as const,
        name: file.name,
        path: file.name,
        mediaType: file.type || "application/octet-stream",
        data: btoa("file"),
      };
    });
    historyRef.current = pushDocHistory(historyRef.current, doc);
    const result = insertFilesAtBoundary(doc, incoming, boundary);
    if (result.rejectedCount > 0) {
      setRejectedNotice("파일은 4개까지 붙일 수 있어요. " + result.rejectedCount + "개는 붙이지 못했어요.");
    }
    setDoc(result.doc);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLElement>) => {
    if (
      isExactShiftArrowUp(e.nativeEvent) &&
      canCycleEffort({
        focused: true,
        overlayOwner: "none",
        imeComposing: false,
        locked: false,
        rawTextLength: serializeSegments(doc.segments, doc.attachments).length,
        attachmentCount: doc.attachments.length,
        pendingAttachmentCount: 0,
        selectionCollapsed: doc.selection.anchor === doc.selection.focus,
        pendingChange: false,
        levels,
        currentEffort: effort,
      })
    ) {
      e.preventDefault();
      const token = guardRef.current.beginPress();
      if (!token) return;
      const next = nextEffortLevel(levels, effort);
      if (next && (next === "low" || next === "medium" || next === "high")) {
        setEffort(next);
        setEffortChanges((n) => n + 1);
      }
      guardRef.current.settle(token);
    }
  };

  const frameStyle = stripWidth > 0 ? { width: stripWidth + 32 + "px" } : { maxWidth: "680px" };

  return (
    <div
      className="message-dock voice-composer"
      data-surface={surface}
      style={{ margin: "0 auto", ...frameStyle }}
    >
      <div className="relative" style={{ "--composer-bg": "var(--lift)" } as React.CSSProperties}>
        <ComposerFrame aria-label="입력창" data-testid="composer-frame">
          <div style={stripWidth > 0 ? { width: stripWidth + "px" } : undefined}>
            <AttachmentStrip
              items={doc.attachments}
              onRemove={(id) => {
                historyRef.current = pushDocHistory(historyRef.current, doc);
                setDoc(removeAttachmentAtomic(doc, id));
              }}
            />
          </div>
          <ComposerInlineEditor
            doc={doc}
            onDocChange={applyDoc}
            onDropFiles={handleDropFiles}
            onPasteFiles={handleDropFiles}
            onUndo={() => {
              const u = undoDocHistory(historyRef.current, doc);
              if (!u) return false;
              historyRef.current = u.history;
              setDoc(u.doc);
              return true;
            }}
            onRedo={() => {
              const r = redoDocHistory(historyRef.current, doc);
              if (!r) return false;
              historyRef.current = r.history;
              setDoc(r.doc);
              return true;
            }}
            onKeyDown={handleKeyDown}
            ariaLabel="메시지"
            testId="measure-editor"
            placeholder="메시지를 입력하세요"
          />
          <ComposerToolbar className="message-responsive">
            <button
              type="button"
              data-testid="effort-indicator"
              data-effort={effort}
              data-effort-changes={effortChanges}
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
                padding: "0 8px",
                height: "28px",
                fontSize: "var(--t-ui)",
                color: "var(--fg3)",
              }}
            >
              <span>모델 · {effort}</span>
              <ComposerEffortKeycap label={keycapLabel} />
            </button>
            <span data-testid="rejected-notice">{rejectedNotice}</span>
          </ComposerToolbar>
        </ComposerFrame>
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Harness />);
`;

writeFileSync(resolve(tempDir, "index.html"), entryHtml);
writeFileSync(resolve(tempDir, "main.tsx"), entryTsx);

function overlapArea(a, b) {
  const x = Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left));
  const y = Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
  return x * y;
}

const server = await createServer({
  root: tempDir,
  configFile: false,
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": resolve(webRoot, "src"),
    },
  },
  server: {
    host: "127.0.0.1",
    port: 0,
    fs: {
      allow: [webRoot, tempDir, resolve(webRoot, "../..")],
    },
  },
  logLevel: "error",
});

let browser;
const report = [];

try {
  await server.listen();
  const addr = server.httpServer.address();
  const baseUrl = `http://127.0.0.1:${addr.port}`;
  browser = await chromium.launch({ headless: true });

  for (const theme of ["light", "dark"]) {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    await page.goto(`${baseUrl}/?mode=measure&theme=${theme}&count=4&os=mac`, {
      waitUntil: "networkidle",
    });
    await page.waitForSelector('[data-testid="composer-attachments"]');

    const metrics = await page.evaluate(() => {
      const strip = document.querySelector('[data-testid="composer-attachments"]');
      const editor = document.querySelector('[data-testid="measure-editor"]');
      const keycap = document.querySelector('[data-testid="composer-effort-keycap"]');
      const cards = Array.from(document.querySelectorAll(".composer-file-image"));
      const chips = Array.from(document.querySelectorAll("[data-composer-chip]"));

      const r = (el) => {
        const b = el.getBoundingClientRect();
        return { left: b.left, top: b.top, right: b.right, bottom: b.bottom, width: b.width, height: b.height };
      };
      const stripRect = r(strip);
      const editorRect = r(editor);
      const cardMetrics = cards.map((card) => {
        const thumb = card.querySelector(".composer-file-thumb");
        const rank = card.querySelector(".composer-file-rank");
        const name = card.querySelector(".composer-file-name");
        const remove = card.querySelector(".composer-file-remove");
        return {
          card: r(card),
          thumb: r(thumb),
          rank: r(rank),
          name: r(name),
          remove: r(remove),
        };
      });
      const chipMetrics = chips.map((chip) => ({
        text: chip.textContent,
        rect: r(chip),
        clientRects: chip.getClientRects().length,
      }));
      return {
        stripHeight: stripRect.height,
        stripToEditorGap: editorRect.top - stripRect.bottom,
        stripOverflow: strip.scrollWidth - strip.clientWidth,
        docOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        cardMetrics,
        chipMetrics,
        keycapRect: r(keycap),
        keycapText: keycap.textContent,
      };
    });

    assert.ok(
      Math.abs(metrics.stripHeight - 48) <= 2,
      `[${theme}] strip height expected 48±2, got ${metrics.stripHeight}`,
    );
    assert.ok(
      Math.abs(metrics.stripToEditorGap - 12) <= 2,
      `[${theme}] strip-to-editor gap expected 12±2, got ${metrics.stripToEditorGap}`,
    );
    assert.equal(metrics.docOverflow, 0, `[${theme}] doc horizontal overflow must be 0`);
    assert.equal(metrics.stripOverflow, 0, `[${theme}] strip overflow at 1440px must be 0`);
    assert.equal(metrics.cardMetrics.length, 4);

    let maxOverlap = 0;
    for (const cm of metrics.cardMetrics) {
      assert.ok(Math.abs(cm.card.width - 144) <= 1, `[${theme}] card width ${cm.card.width}`);
      assert.ok(Math.abs(cm.card.height - 48) <= 1, `[${theme}] card height ${cm.card.height}`);
      const pairs = [
        [cm.thumb, cm.rank],
        [cm.thumb, cm.name],
        [cm.thumb, cm.remove],
        [cm.rank, cm.name],
        [cm.rank, cm.remove],
        [cm.name, cm.remove],
      ];
      for (const [a, b] of pairs) {
        maxOverlap = Math.max(maxOverlap, overlapArea(a, b));
      }
    }
    assert.equal(maxOverlap, 0, `[${theme}] card internal overlap must be 0px, got ${maxOverlap}`);
    for (const chip of metrics.chipMetrics) {
      assert.equal(chip.clientRects, 1, `[${theme}] chip must stay single-line`);
      assert.ok(Math.abs(chip.rect.height - 20) <= 1, `[${theme}] chip height ${chip.rect.height}`);
    }
    assert.ok(
      Math.abs(metrics.keycapRect.height - 20) <= 1,
      `[${theme}] keycap height ${metrics.keycapRect.height}`,
    );

    report.push({
      theme,
      stripHeight: Number(metrics.stripHeight.toFixed(2)),
      gap: Number(metrics.stripToEditorGap.toFixed(2)),
      cardW: Number(metrics.cardMetrics[0].card.width.toFixed(2)),
      cardH: Number(metrics.cardMetrics[0].card.height.toFixed(2)),
      badgeW: Number(metrics.cardMetrics[0].rank.width.toFixed(2)),
      badgeH: Number(metrics.cardMetrics[0].rank.height.toFixed(2)),
      removeW: Number(metrics.cardMetrics[0].remove.width.toFixed(2)),
      removeH: Number(metrics.cardMetrics[0].remove.height.toFixed(2)),
      chipH: Number(metrics.chipMetrics[0].rect.height.toFixed(2)),
      keycapH: Number(metrics.keycapRect.height.toFixed(2)),
      overlap: maxOverlap,
      overflow: metrics.docOverflow,
    });
    await context.close();
  }

  for (const [surface, os, expectedLabel] of [
    ["thread", "mac", "⇧↑"],
    ["bot", "windows", "Shift+↑"],
    ["room", "mac", "⇧↑"],
  ]) {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    await page.goto(`${baseUrl}/?mode=empty&theme=dark&os=${os}&surface=${surface}`, {
      waitUntil: "networkidle",
    });
    await page.waitForSelector('[data-testid="measure-editor"]');
    const label = await page.locator('[data-testid="composer-effort-keycap"]').textContent();
    assert.equal(label, expectedLabel, `[${surface}/${os}] keycap label mismatch`);

    const editor = page.locator('[data-testid="measure-editor"]');
    await editor.click();
    await page.keyboard.down("Shift");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.up("Shift");
    assert.equal(
      await page.locator('[data-testid="effort-indicator"]').getAttribute("data-effort"),
      "medium",
      `[${surface}/${os}] Shift+ArrowUp should cycle low->medium`,
    );

    await page.keyboard.type(" ");
    await page.keyboard.down("Shift");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.up("Shift");
    assert.equal(
      await page.locator('[data-testid="effort-indicator"]').getAttribute("data-effort"),
      "medium",
      `[${surface}/${os}] Shift+ArrowUp must NOT fire with whitespace`,
    );

    await page.goto(`${baseUrl}/?mode=drop&theme=light&os=${os}&surface=${surface}`, {
      waitUntil: "networkidle",
    });
    await page.waitForSelector('[data-testid="measure-editor"]');

    const dropResult = await page.evaluate(async () => {
      const editor = document.querySelector('[data-testid="measure-editor"]');
      const wrap = editor.parentElement;
      const box = editor.getBoundingClientRect();
      const dt = new DataTransfer();
      dt.items.add(new File(["a"], "A.png", { type: "image/png" }));
      dt.items.add(new File(["b"], "B.png", { type: "image/png" }));
      dt.items.add(new File(["c"], "C.png", { type: "image/png" }));
      wrap.dispatchEvent(
        new DragEvent("dragover", { bubbles: true, cancelable: true, clientX: box.left + 20, clientY: box.top + 12, dataTransfer: dt }),
      );
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const caretShown = Boolean(document.querySelector('[data-testid="composer-drop-caret"]'));
      wrap.dispatchEvent(
        new DragEvent("dragleave", { bubbles: true, cancelable: true, relatedTarget: document.body }),
      );
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const caretCleared = !document.querySelector('[data-testid="composer-drop-caret"]');
      wrap.dispatchEvent(
        new DragEvent("drop", { bubbles: true, cancelable: true, clientX: box.left + 20, clientY: box.top + 12, dataTransfer: dt }),
      );
      await new Promise((r) => setTimeout(r, 50));
      return {
        caretShown,
        caretCleared,
        badges: Array.from(document.querySelectorAll('[data-testid="attachment-rank-badge"]')).map((x) => x.textContent),
        chips: Array.from(document.querySelectorAll("[data-composer-chip]")).map((x) => x.textContent),
      };
    });
    assert.equal(dropResult.caretShown, true, `[${surface}] drop caret must show on dragover`);
    assert.equal(dropResult.caretCleared, true, `[${surface}] drop caret must clear on dragleave`);
    assert.deepEqual(dropResult.badges, ["#1", "#2", "#3"]);
    assert.deepEqual(dropResult.chips, ["[Image #1]", "[Image #2]", "[Image #3]"]);

    await page.getByRole("button", { name: "이미지 2, B.png 빼기" }).click();
    await page.waitForTimeout(30);
    const afterRemove = await page.evaluate(() => ({
      badges: Array.from(document.querySelectorAll('[data-testid="attachment-rank-badge"]')).map((x) => x.textContent),
      chips: Array.from(document.querySelectorAll("[data-composer-chip]")).map((x) => x.textContent),
    }));
    assert.deepEqual(afterRemove.badges, ["#1", "#2"], `[${surface}] badges must renumber`);
    assert.deepEqual(afterRemove.chips, ["[Image #1]", "[Image #2]"], `[${surface}] chips must renumber`);

    const pasteAndLimit = await page.evaluate(async () => {
      const editor = document.querySelector('[data-testid="measure-editor"]');
      const wrap = editor.parentElement;
      const box = editor.getBoundingClientRect();
      editor.focus();
      const sel = window.getSelection();
      const range = document.createRange();
      range.selectNodeContents(editor);
      range.collapse(false);
      sel.removeAllRanges();
      sel.addRange(range);
      const pasteEvent = new ClipboardEvent("paste", {
        bubbles: true,
        cancelable: true,
        clipboardData: new DataTransfer(),
      });
      pasteEvent.clipboardData.setData("text/plain", "[Image #1]");
      editor.dispatchEvent(pasteEvent);
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const chipCountAfterPaste = document.querySelectorAll("[data-composer-chip]").length;

      const dtPdfAndMore = new DataTransfer();
      dtPdfAndMore.items.add(new File(["pdf"], "notes.pdf", { type: "application/pdf" }));
      dtPdfAndMore.items.add(new File(["d"], "D.png", { type: "image/png" }));
      dtPdfAndMore.items.add(new File(["e"], "E.png", { type: "image/png" }));
      wrap.dispatchEvent(
        new DragEvent("drop", { bubbles: true, cancelable: true, clientX: box.left + 20, clientY: box.top + 12, dataTransfer: dtPdfAndMore }),
      );
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      return {
        chipCountAfterPaste,
        badgesAfter5th: Array.from(document.querySelectorAll('[data-testid="attachment-rank-badge"]')).map((x) => x.textContent),
        totalCardsAfter5th: document.querySelectorAll(".composer-file").length,
        notice: document.querySelector('[data-testid="rejected-notice"]')?.textContent ?? "",
      };
    });
    assert.equal(pasteAndLimit.chipCountAfterPaste, 2, `[${surface}] pasted literal must not create a chip`);
    assert.deepEqual(pasteAndLimit.badgesAfter5th, ["#1", "#2", "#3"], `[${surface}] PDF must remain unnumbered`);
    assert.equal(pasteAndLimit.totalCardsAfter5th, 4, `[${surface}] total attachments capped at 4`);
    assert.equal(pasteAndLimit.notice, "파일은 4개까지 붙일 수 있어요. 1개는 붙이지 못했어요.");

    await context.close();
  }

  const widthChecks = [];
  for (const w of [599, 600, 601]) {
    const context = await browser.newContext({ viewport: { width: 1000, height: 720 } });
    const page = await context.newPage();
    await page.goto(`${baseUrl}/?mode=measure&theme=light&count=4&stripWidth=${w}`, {
      waitUntil: "networkidle",
    });
    await page.waitForSelector('[data-testid="composer-attachments"]');
    const overflow = await page.evaluate(() => {
      const strip = document.querySelector('[data-testid="composer-attachments"]');
      return strip.scrollWidth - strip.clientWidth;
    });
    widthChecks.push({ innerWidth: w, overflow });
    if (w === 599) assert.equal(overflow, 1, `599px strip should scroll by 1px, got ${overflow}`);
    else assert.equal(overflow, 0, `${w}px strip should not scroll, got ${overflow}`);
    await context.close();
  }

  console.log(JSON.stringify({ status: "PASS", report, widthChecks }, null, 2));
} finally {
  if (browser) await browser.close();
  await server.close();
  rmSync(tempDir, { recursive: true, force: true });
}
