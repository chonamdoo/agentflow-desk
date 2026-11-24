import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { setRequestMobileSession } from "../src/network/ingress";
import { createStudioRoutes } from "../src/studios/studio-routes";
import { StudioStore } from "../src/studios/studio-store";
import { MAX_VISUAL_EVIDENCE_BYTES } from "../src/studios/studio-types";

const LOCAL_ORIGIN = ["http:", "", "localhost"].join("/");

const PNG_1X1_BYTES = Buffer.from(
  "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000a49444154789c63000100000500010d0a2db40000000049454e44ae426082",
  "hex",
);
const JPEG_MIN_BYTES = Buffer.from([
  0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00,
]);
const WEBP_MIN_BYTES = Buffer.from([
  0x52, 0x49, 0x46, 0x46, 0x1a, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x20,
]);

const tempDirs: string[] = [];

function makeTempHome(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-p3-studios-"));
  tempDirs.push(dir);
  return dir;
}

function makeReadonlyRequest(path: string, init?: RequestInit): Request {
  const req = new Request(`${LOCAL_ORIGIN}${path}`, init);
  setRequestMobileSession(req, { id: "mob-ro-1", scope: "mobile:readonly" });
  return req;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe("P3-5 Universal Non-Dev Multi-Studio Workspace", () => {
  it("seeds all 5 starter non-dev templates and supports custom studios, search, category, and active filters", async () => {
    const home = makeTempHome();
    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    const initialRes = await app.request("/");
    expect(initialRes.status).toBe(200);
    const initialBody = (await initialRes.json()) as {
      studios: Array<{ id: string; name: string; category: string }>;
      totalCount: number;
      activeTotalCount: number;
      countsByCategory: Record<string, number>;
    };
    expect(initialBody.totalCount).toBe(5);
    expect(initialBody.activeTotalCount).toBe(0);
    const names = initialBody.studios.map((s) => s.name);
    expect(names).toContain("스케치·유머 쇼츠");
    expect(names).toContain("롱폼 다큐/해설");
    expect(names).toContain("네이버 블로그·카드뉴스");
    expect(names).toContain("인스타·스레드·틱톡 SNS");
    expect(names).toContain("리서치·기획 운영");

    const createRes = await app.request("/", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "brand-podcast",
        name: "브랜드 팟캐스트 본부",
        category: "custom",
        description: "주간 오디오 에피소드 대본 및 게스트 리서치",
        channelCount: 2,
        tags: ["팟캐스트", "오디오"],
      }),
    });
    expect(createRes.status).toBe(201);

    const sessRes = await app.request("/brand-podcast/sessions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "ep-01",
        title: "EP.01 오프닝 기획",
        status: "running",
        model: "claude-sonnet-4-6",
        provider: "anthropic",
        effort: "high",
        contextUsedPct: 42,
        activeCount: 2,
      }),
    });
    expect(sessRes.status).toBe(201);

    const activeRes = await app.request("/?activeOnly=true");
    expect(activeRes.status).toBe(200);
    const activeBody = (await activeRes.json()) as {
      studios: Array<{ id: string; activeCount: number }>;
      activeTotalCount: number;
    };
    expect(activeBody.activeTotalCount).toBe(1);
    expect(activeBody.studios).toHaveLength(1);
    expect(activeBody.studios[0]?.id).toBe("brand-podcast");
    expect(activeBody.studios[0]?.activeCount).toBe(2);

    const searchRes = await app.request(`/?q=${encodeURIComponent("카드뉴스")}`);
    expect(searchRes.status).toBe(200);
    const searchBody = (await searchRes.json()) as {
      studios: Array<{ id: string }>;
    };
    expect(searchBody.studios.map((s) => s.id)).toEqual(["tpl-blog-cardnews"]);

    const catRes = await app.request("/?category=shorts");
    expect(catRes.status).toBe(200);
    const catBody = (await catRes.json()) as {
      studios: Array<{ id: string }>;
    };
    expect(catBody.studios.map((s) => s.id)).toEqual(["tpl-shorts-sketch"]);
  });

  it("rejects path traversal, control characters, and symlink escape on write and read", async () => {
    const home = makeTempHome();
    const outsideDir = makeTempHome();
    const outsideSecret = join(outsideDir, "secret.txt");
    writeFileSync(outsideSecret, "TOP_SECRET_VALUE", "utf8");

    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    const traversalNames = [
      "../escape.md",
      "../../etc/passwd",
      "nested/file.md",
      "nested\\file.md",
      ".hidden.md",
      "bad\u0000name.md",
      "bad\u0007bell.md",
    ];
    for (const filename of traversalNames) {
      const res = await app.request("/tpl-shorts-sketch/deliverables", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          filename,
          kind: "spec",
          mimeType: "text/markdown",
          contentBase64: Buffer.from("hello", "utf8").toString("base64"),
        }),
      });
      expect(res.status).toBe(400);
    }

    expect(() =>
      store.readContainedFile(["tpl-shorts-sketch", "artifacts"], "../catalog.json", 1024),
    ).toThrow();
    expect(() => store.readContainedFile(["..", "outside"], "secret.txt", 1024)).toThrow();

    const validRes = await app.request("/tpl-shorts-sketch/deliverables", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "art-safe-1",
        filename: "기준서.md",
        kind: "spec",
        mimeType: "text/markdown",
        contentBase64: Buffer.from("# 쇼츠 기준서\n", "utf8").toString("base64"),
      }),
    });
    expect(validRes.status).toBe(201);

    const artifactDiskPath = join(
      home,
      "studios",
      "tpl-shorts-sketch",
      "artifacts",
      "art-safe-1.md",
    );
    expect(existsSync(artifactDiskPath)).toBe(true);
    if (process.platform !== "win32") {
      expect(lstatSync(artifactDiskPath).mode & 0o777).toBe(0o600);
    }

    unlinkSync(artifactDiskPath);
    symlinkSync(outsideSecret, artifactDiskPath);

    const symlinkReadRes = await app.request("/tpl-shorts-sketch/deliverables/art-safe-1/content");
    expect(symlinkReadRes.status).toBe(400);

    const symlinkHome = makeTempHome();
    symlinkSync(outsideDir, join(symlinkHome, "studios"));
    expect(() => new StudioStore({ home: symlinkHome })).toThrow();
  });

  it("rejects image/svg+xml, text/html, spoofed PNG headers, and oversized payloads fail-closed while serving safe PNG/JPEG/WebP", async () => {
    const home = makeTempHome();
    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    store.createSession("tpl-shorts-sketch", {
      id: "sess-1",
      title: "컷 검수 세션",
      status: "running",
      model: "claude-sonnet-4-6",
      provider: "anthropic",
      effort: "medium",
      contextUsedPct: 35,
      activeCount: 1,
    });

    const svgPayload = Buffer.from("<svg><script>alert(1)</script></svg>");
    const svgRes = await app.request("/tpl-shorts-sketch/sessions/sess-1/evidence", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        filename: "evil.svg",
        mimeType: "image/svg+xml",
        dataBase64: svgPayload.toString("base64"),
      }),
    });
    expect(svgRes.status).toBe(415);

    const htmlRes = await app.request("/tpl-shorts-sketch/sessions/sess-1/evidence", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        filename: "evil.html",
        mimeType: "text/html",
        dataBase64: Buffer.from("<html><script>alert(1)</script></html>").toString("base64"),
      }),
    });
    expect(htmlRes.status).toBe(415);

    const spoofedPngRes = await app.request("/tpl-shorts-sketch/sessions/sess-1/evidence", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        filename: "fake.png",
        mimeType: "image/png",
        dataBase64: svgPayload.toString("base64"),
      }),
    });
    expect(spoofedPngRes.status).toBe(415);

    const oversizedPayload = Buffer.alloc(MAX_VISUAL_EVIDENCE_BYTES + 16, 0);
    PNG_1X1_BYTES.copy(oversizedPayload, 0);
    const tooLargeRes = await app.request("/tpl-shorts-sketch/sessions/sess-1/evidence", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        filename: "huge.png",
        mimeType: "image/png",
        dataBase64: oversizedPayload.toString("base64"),
      }),
    });
    expect(tooLargeRes.status).toBe(413);

    for (const [id, filename, mimeType, bytes] of [
      ["ev-png", "sheet-01.png", "image/png", PNG_1X1_BYTES],
      ["ev-jpg", "sheet-02.jpg", "image/jpeg", JPEG_MIN_BYTES],
      ["ev-webp", "sheet-03.webp", "image/webp", WEBP_MIN_BYTES],
    ] as const) {
      const okRes = await app.request("/tpl-shorts-sketch/sessions/sess-1/evidence", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          id,
          filename,
          mimeType,
          dataBase64: bytes.toString("base64"),
          caption: `프레임 ${filename}`,
        }),
      });
      expect(okRes.status).toBe(201);

      const contentRes = await app.request(`/tpl-shorts-sketch/evidence/${id}/content`);
      expect(contentRes.status).toBe(200);
      expect(contentRes.headers.get("content-type")).toBe(mimeType);
      expect(contentRes.headers.get("x-content-type-options")).toBe("nosniff");
      expect(contentRes.headers.get("content-security-policy")).toContain("sandbox");
      const received = Buffer.from(await contentRes.arrayBuffer());
      expect(received.equals(bytes)).toBe(true);
    }
  });

  it("enforces mobile:readonly strictly: allows GET and rejects POST/PATCH/DELETE with 403", async () => {
    const home = makeTempHome();
    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    store.createSession("tpl-shorts-sketch", {
      id: "sess-ro",
      title: "읽기 테스트",
      status: "idle",
      model: "claude-sonnet-4-6",
      provider: "anthropic",
      effort: "medium",
      contextUsedPct: 12,
      activeCount: 0,
    });
    const artifact = store.registerDeliverable("tpl-shorts-sketch", {
      id: "art-ro",
      sessionId: "sess-ro",
      filename: "final_receipt.json",
      kind: "receipt",
      mimeType: "application/json",
      contentBase64: Buffer.from(JSON.stringify({ views: 1200 })).toString("base64"),
      unverifiedReason: "조회수 집계 미검증",
    });

    const getPaths = [
      "/",
      "/vault",
      "/tpl-shorts-sketch",
      "/tpl-shorts-sketch/sessions",
      "/tpl-shorts-sketch/deliverables",
      `/tpl-shorts-sketch/deliverables/${artifact.id}/content`,
      "/tpl-shorts-sketch/sessions/sess-ro/evidence",
    ];
    for (const path of getPaths) {
      const res = await app.request(makeReadonlyRequest(path));
      expect(res.status).toBe(200);
    }

    const blockedMutations: Array<{ path: string; method: string; body?: unknown }> = [
      {
        path: "/",
        method: "POST",
        body: { name: "차단됨", category: "custom", description: "readonly blocked" },
      },
      {
        path: "/tpl-shorts-sketch",
        method: "PATCH",
        body: { name: "수정 시도" },
      },
      {
        path: "/tpl-shorts-sketch",
        method: "DELETE",
      },
      {
        path: "/tpl-shorts-sketch/sessions",
        method: "POST",
        body: {
          title: "차단 세션",
          model: "claude-sonnet-4-6",
          provider: "anthropic",
        },
      },
      {
        path: "/tpl-shorts-sketch/deliverables",
        method: "POST",
        body: {
          filename: "blocked.md",
          kind: "spec",
          mimeType: "text/markdown",
          contentBase64: Buffer.from("x").toString("base64"),
        },
      },
      {
        path: `/tpl-shorts-sketch/deliverables/${artifact.id}/sign-off`,
        method: "POST",
        body: { decision: "approved", confirmedHuman: true, reviewer: "mobile-user" },
      },
      {
        path: "/tpl-shorts-sketch/sessions/sess-ro/evidence",
        method: "POST",
        body: {
          filename: "blocked.png",
          mimeType: "image/png",
          dataBase64: PNG_1X1_BYTES.toString("base64"),
        },
      },
    ];

    for (const reqSpec of blockedMutations) {
      const res = await app.request(
        makeReadonlyRequest(reqSpec.path, {
          method: reqSpec.method,
          headers: reqSpec.body ? { "Content-Type": "application/json" } : undefined,
          body: reqSpec.body ? JSON.stringify(reqSpec.body) : undefined,
        }),
      );
      expect(res.status).toBe(403);
      const body = (await res.json()) as { error: { code: string } };
      expect(body.error.code).toBe("mobile_scope_denied");
    }
  });

  it("enforces atomic persist-before-commit on write failure without mutating memory or disk", () => {
    const home = makeTempHome();
    let failRename = false;
    const store = new StudioStore({
      home,
      fsHooks: {
        renameSync: (oldPath, newPath) => {
          if (failRename && newPath.endsWith("catalog.json")) {
            throw new Error("Simulated ENOSPC during catalog rename");
          }
          renameSync(oldPath, newPath);
        },
      },
    });

    const catalogFile = join(home, "studios", "catalog.json");
    const diskBefore = readFileSync(catalogFile, "utf8");
    const studiosBefore = store.listStudios().totalCount;

    failRename = true;
    expect(() =>
      store.createStudio({
        id: "should-rollback",
        name: "실패 시 롤백",
        category: "custom",
        description: "디스크 저장 실패 테스트",
        channelCount: 1,
        tags: [],
      }),
    ).toThrow("Simulated ENOSPC");

    expect(store.listStudios().totalCount).toBe(studiosBefore);
    expect(readFileSync(catalogFile, "utf8")).toBe(diskBefore);

    expect(() =>
      store.registerDeliverable("tpl-shorts-sketch", {
        id: "art-rollback",
        filename: "rollback.md",
        kind: "spec",
        mimeType: "text/markdown",
        contentBase64: Buffer.from("should not persist").toString("base64"),
      }),
    ).toThrow("Simulated ENOSPC");

    expect(store.listDeliverables()).toHaveLength(0);
    expect(
      existsSync(join(home, "studios", "tpl-shorts-sketch", "artifacts", "art-rollback.md")),
    ).toBe(false);

    const leftoverTmps = readdirSync(join(home, "studios")).filter((f) => f.endsWith(".tmp"));
    expect(leftoverTmps).toEqual([]);
  });

  it("keeps unverified deliverables unverified until explicit human sign-off and never mutates .agent-flow ledgers", async () => {
    const home = makeTempHome();
    const afLedgerDir = join(home, ".agent-flow");
    mkdirSync(afLedgerDir, { recursive: true });
    const sentinelPath = join(afLedgerDir, "sentinel.txt");
    writeFileSync(sentinelPath, "UNCHANGED_LEDGER_SENTINEL", "utf8");

    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    const regRes = await app.request("/tpl-longform-docu/deliverables", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "art-history",
        filename: "게시이력.json",
        kind: "history",
        mimeType: "application/json",
        contentBase64: Buffer.from(JSON.stringify({ license: "CC-BY-4.0", clips: 4 })).toString(
          "base64",
        ),
        unverifiedReason: "외부 음원 라이선스 원문 미확인",
      }),
    });
    expect(regRes.status).toBe(201);
    const regBody = (await regRes.json()) as {
      deliverable: {
        verified: boolean;
        verificationStatus: string;
        unverifiedReason: string | null;
      };
    };
    expect(regBody.deliverable.verified).toBe(false);
    expect(regBody.deliverable.verificationStatus).toBe("unverified");
    expect(regBody.deliverable.unverifiedReason).toBe("외부 음원 라이선스 원문 미확인");

    const noConfirmRes = await app.request("/tpl-longform-docu/deliverables/art-history/sign-off", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        decision: "approved",
        confirmedHuman: false,
        reviewer: "auto-bot",
      }),
    });
    expect(noConfirmRes.status).toBe(400);
    expect(store.getStudio("tpl-longform-docu").deliverables[0]?.verified).toBe(false);

    const recheckRes = await app.request("/tpl-longform-docu/deliverables/art-history/sign-off", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        decision: "recheck_requested",
        confirmedHuman: true,
        reviewer: "namdoo",
        recheckReason: "2번 클립 출처 링크 누락",
      }),
    });
    expect(recheckRes.status).toBe(200);
    const recheckBody = (await recheckRes.json()) as {
      deliverable: {
        verified: boolean;
        verificationStatus: string;
        unverifiedReason: string | null;
      };
    };
    expect(recheckBody.deliverable.verified).toBe(false);
    expect(recheckBody.deliverable.verificationStatus).toBe("recheck_requested");
    expect(recheckBody.deliverable.unverifiedReason).toBe("2번 클립 출처 링크 누락");

    const approveRes = await app.request("/tpl-longform-docu/deliverables/art-history/sign-off", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        decision: "approved",
        confirmedHuman: true,
        reviewer: "namdoo",
        note: "음원 라이선스 및 출처 직접 확인 완료",
      }),
    });
    expect(approveRes.status).toBe(200);
    const approveBody = (await approveRes.json()) as {
      deliverable: {
        verified: boolean;
        verificationStatus: string;
        unverifiedReason: string | null;
        signOffHistory: Array<{ decision: string; reviewer: string; confirmedHuman: boolean }>;
      };
    };
    expect(approveBody.deliverable.verified).toBe(true);
    expect(approveBody.deliverable.verificationStatus).toBe("verified");
    expect(approveBody.deliverable.unverifiedReason).toBeNull();
    expect(approveBody.deliverable.signOffHistory).toHaveLength(2);
    expect(approveBody.deliverable.signOffHistory[1]?.confirmedHuman).toBe(true);

    const reloadedStore = new StudioStore({ home });
    expect(reloadedStore.getStudio("tpl-longform-docu").deliverables[0]?.verified).toBe(true);

    expect(readdirSync(afLedgerDir)).toEqual(["sentinel.txt"]);
    expect(readFileSync(sentinelPath, "utf8")).toBe("UNCHANGED_LEDGER_SENTINEL");
  });
});
