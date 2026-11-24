import {
  existsSync,
  fchmodSync,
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
import { BotRecipeCatalog } from "../src/studios/bot-recipes";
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

function makeHumanStandardRequest(path: string, init?: RequestInit): Request {
  const req = new Request(`${LOCAL_ORIGIN}${path}`, init);
  setRequestMobileSession(req, { id: "namdoo-verified", scope: "mobile:standard" });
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

describe("P3-5 Universal Non-Dev Multi-Studio Workspace & Bot Diversity", () => {
  it("seeds all 5 starter non-dev templates, supports custom studios and filters, and blocks activeCount spoofing", async () => {
    const home = makeTempHome();
    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    const initialRes = await app.request("/");
    expect(initialRes.status).toBe(200);
    const initialBody = (await initialRes.json()) as {
      studios: Array<{ id: string; name: string; category: string }>;
      totalCount: number;
      activeTotalCount: number;
    };
    expect(initialBody.totalCount).toBe(5);
    expect(initialBody.activeTotalCount).toBe(0);
    const names = initialBody.studios.map((s) => s.name);
    expect(names).toContain("스케치·유머 쇼츠");
    expect(names).toContain("롱폼 다큐/해설");
    expect(names).toContain("네이버 블로그·카드뉴스");
    expect(names).toContain("인스타·스레드·틱톡 SNS");
    expect(names).toContain("리서치·기획 운영");

    const spoofPatch = await app.request("/tpl-shorts-sketch", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ activeCount: 99 }),
    });
    expect(spoofPatch.status).toBe(400);

    for (const reservedId of ["recipes", "vault", "bot"]) {
      const reservedRes = await app.request("/", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          id: reservedId,
          name: "예약어 충돌 시도",
          category: "custom",
          description: "정적 라우트와 겹치는 ID 차단 검증",
        }),
      });
      expect(reservedRes.status).toBe(400);
    }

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
    expect(activeBody.studios[0]?.id).toBe("brand-podcast");
    expect(activeBody.studios[0]?.activeCount).toBe(2);

    const searchRes = await app.request(`/?q=${encodeURIComponent("카드뉴스")}`);
    expect(searchRes.status).toBe(200);
    const searchBody = (await searchRes.json()) as { studios: Array<{ id: string }> };
    expect(searchBody.studios.map((s) => s.id)).toEqual(["tpl-blog-cardnews"]);

    const catRes = await app.request("/?category=shorts");
    expect(catRes.status).toBe(200);
    const catBody = (await catRes.json()) as { studios: Array<{ id: string }> };
    expect(catBody.studios.map((s) => s.id)).toEqual(["tpl-shorts-sketch"]);
  });

  it("provides 6 built-in bot recipes and persists custom/cloned recipes safely under <home>/studios/", async () => {
    const home = makeTempHome();
    const store = new StudioStore({ home });
    const recipes = new BotRecipeCatalog({ store });
    const app = createStudioRoutes({ store, recipes });

    const listRes = await app.request("/recipes");
    expect(listRes.status).toBe(200);
    const listBody = (await listRes.json()) as {
      recipes: Array<{ id: string; locales: string[]; targetPlatforms: string[] }>;
      totalCount: number;
    };
    expect(listBody.totalCount).toBe(6);
    const ids = listBody.recipes.map((r) => r.id);
    expect(ids).toEqual([
      "shorts-video-qa",
      "animation-recipe-multilingual",
      "sns-cardnews-carousel",
      "editorial-blog-briefing",
      "longform-explainer",
      "research-ops-bot",
    ]);

    const jaRes = await app.request("/recipes?locale=ja");
    expect(jaRes.status).toBe(200);
    const jaBody = (await jaRes.json()) as { recipes: Array<{ id: string }> };
    expect(jaBody.recipes.map((r) => r.id)).toEqual(["animation-recipe-multilingual"]);

    const cloneRes = await app.request("/recipes/sns-cardnews-carousel/clone", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "sns-cardnews-jp",
        name: "일본 인스타·스레드 카드뉴스 봇",
        locales: ["ko", "ja"],
        targetPlatforms: ["instagram", "threads", "tiktok"],
      }),
    });
    expect(cloneRes.status).toBe(201);

    const badImageTemplateRes = await app.request("/recipes", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "bad-image-tpl",
        name: "이미지 템플릿 오류",
        category: "custom",
        description: "텍스트 초기값에 image/png 지정 시 400 거부",
        targetPlatforms: ["web"],
        locales: ["ko"],
        pipelineStages: ["초안"],
        criteriaMarkdown: "# 기준표",
        artifactTemplates: [
          {
            filename: "cover.png",
            kind: "media",
            mimeType: "image/png",
            initialContent: "not real png bytes",
            unverifiedReason: "이미지",
          },
        ],
        qaChecks: ["확인"],
      }),
    });
    expect(badImageTemplateRes.status).toBe(400);

    const longRecipeId = `custom-recipe-${"a".repeat(42)}`;
    const longRecipeRes = await app.request("/recipes", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: longRecipeId,
        name: "긴 설명·긴 ID 커스텀 레시피",
        category: "research_ops",
        description: "가".repeat(560),
        targetPlatforms: ["web", "telegram"],
        locales: ["ko"],
        pipelineStages: ["수집", "요약"],
        criteriaMarkdown: "# 기준표",
        artifactTemplates: [
          {
            filename: "기준표.md",
            kind: "spec",
            mimeType: "text/markdown",
            initialContent: "# 기준표",
            unverifiedReason: "확인 필요",
          },
        ],
        qaChecks: ["확인"],
      }),
    });
    expect(longRecipeRes.status).toBe(201);

    const botCreateLongRes = await app.request("/bot/command", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        command: `/bot create ${longRecipeId} "긴 레시피 기반 스튜디오"`,
      }),
    });
    expect(botCreateLongRes.status).toBe(201);

    const customRes = await app.request("/recipes", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "custom-newsletter-bot",
        name: "주간 뉴스레터 브리핑 봇",
        category: "research_ops",
        description: "주간 업계 뉴스 수집 및 검증 브리핑 발행",
        targetPlatforms: ["web", "telegram"],
        locales: ["ko"],
        pipelineStages: ["수집", "요약", "출처 확인", "발행"],
        criteriaMarkdown: "# 뉴스레터 기준표\n\n- 1차 원문 링크 필수",
        artifactTemplates: [
          {
            filename: "기준표.md",
            kind: "spec",
            mimeType: "text/markdown",
            initialContent: "# 기준표",
            unverifiedReason: "편집 기준 확인 필요",
          },
        ],
        qaChecks: ["원문 링크 유효성 확인"],
      }),
    });
    expect(customRes.status).toBe(201);

    const recipesDiskPath = join(home, "studios", "bot-recipes.json");
    expect(existsSync(recipesDiskPath)).toBe(true);
    if (process.platform !== "win32") {
      expect(lstatSync(recipesDiskPath).mode & 0o777).toBe(0o600);
    }

    const reloadedStore = new StudioStore({ home });
    const reloadedRecipes = new BotRecipeCatalog({ store: reloadedStore });
    expect(reloadedRecipes.listRecipes()).toHaveLength(9);
    expect(reloadedRecipes.getRecipe("sns-cardnews-jp").clonedFrom).toBe("sns-cardnews-carousel");
    expect(reloadedRecipes.getRecipe("custom-newsletter-bot").isBuiltIn).toBe(false);
  });

  it("dispatches transport-agnostic /bot commands, enforces mobile:readonly, and blocks bot self-approval", async () => {
    const home = makeTempHome();
    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    const roRecipesRes = await app.request(
      makeReadonlyRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ command: "/bot recipes shorts" }),
      }),
    );
    expect(roRecipesRes.status).toBe(200);
    const roRecipesBody = (await roRecipesRes.json()) as {
      verb: string;
      recipes: Array<{ id: string }>;
    };
    expect(roRecipesBody.verb).toBe("recipes");
    expect(roRecipesBody.recipes.map((r) => r.id)).toEqual([
      "shorts-video-qa",
      "animation-recipe-multilingual",
    ]);

    const roCreateRes = await app.request(
      makeReadonlyRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          command:
            '/bot create sns-cardnews-carousel "도쿄 카드뉴스" --locales ko,ja --platforms instagram,threads,tiktok',
        }),
      }),
    );
    expect(roCreateRes.status).toBe(403);
    expect(((await roCreateRes.json()) as { error: { code: string } }).error.code).toBe(
      "mobile_scope_denied",
    );

    const createRes = await app.request("/bot/command", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        command:
          '/bot create sns-cardnews-carousel "도쿄 카드뉴스" --locales ko,ja --platforms instagram,threads,tiktok',
      }),
    });
    expect(createRes.status).toBe(201);
    const createBody = (await createRes.json()) as {
      verb: string;
      studio: { id: string; name: string };
      locales: string[];
      platforms: string[];
    };
    expect(createBody.verb).toBe("create");
    expect(createBody.studio.name).toBe("도쿄 카드뉴스");
    expect(createBody.locales).toEqual(["ko", "ja"]);
    expect(createBody.platforms).toEqual(["instagram", "threads", "tiktok"]);

    const runRes = await app.request("/bot/command", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        command: `/bot run ${createBody.studio.id} "시부야 카페 투어 4x2 카드뉴스"`,
      }),
    });
    expect(runRes.status).toBe(201);
    const runBody = (await runRes.json()) as {
      verb: string;
      session: { id: string; title: string };
      artifacts: Array<{ id: string; filename: string; verified: boolean; sha256: string }>;
    };
    expect(runBody.verb).toBe("run");
    const filenames = runBody.artifacts.map((a) => a.filename);
    expect(filenames).toContain("기준표.md");
    expect(filenames).toContain("진행.md");
    expect(filenames).toContain("_게시이력.json");
    expect(filenames).toContain("final_receipt.json");
    expect(runBody.artifacts.every((a) => a.verified === false)).toBe(true);

    const roStatusRes = await app.request(
      makeReadonlyRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ command: `/bot status ${runBody.session.id}` }),
      }),
    );
    expect(roStatusRes.status).toBe(200);

    const roVaultRes = await app.request(
      makeReadonlyRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ command: `/bot vault ${createBody.studio.id}` }),
      }),
    );
    expect(roVaultRes.status).toBe(200);
    const roVaultBody = (await roVaultRes.json()) as { items: unknown[] };
    expect(roVaultBody.items.length).toBeGreaterThanOrEqual(4);

    const targetArtifact = runBody.artifacts.find((a) => a.filename === "final_receipt.json");
    expect(targetArtifact).toBeDefined();

    const unverifiedCallerApprove = await app.request("/bot/command", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        command: `/bot approve ${createBody.studio.id} ${targetArtifact?.id}`,
        confirmedHuman: true,
        expectedSha256: targetArtifact?.sha256,
      }),
    });
    expect(unverifiedCallerApprove.status).toBe(403);
    expect(((await unverifiedCallerApprove.json()) as { error: { code: string } }).error.code).toBe(
      "bot_self_approval_denied",
    );

    const spoofedHeaderApprove = await app.request(
      makeHumanStandardRequest("/bot/command", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "x-studio-actor-kind": "bot",
        },
        body: JSON.stringify({
          command: `/bot approve ${createBody.studio.id} ${targetArtifact?.id}`,
          confirmedHuman: true,
          expectedSha256: targetArtifact?.sha256,
        }),
      }),
    );
    expect(spoofedHeaderApprove.status).toBe(403);

    const missingShaApprove = await app.request(
      makeHumanStandardRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          command: `/bot approve ${createBody.studio.id} ${targetArtifact?.id}`,
          confirmedHuman: true,
        }),
      }),
    );
    expect(missingShaApprove.status).toBe(400);
    expect(((await missingShaApprove.json()) as { error: { code: string } }).error.code).toBe(
      "expected_sha256_required",
    );

    const roApproveRes = await app.request(
      makeReadonlyRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          command: `/bot approve ${createBody.studio.id} ${targetArtifact?.id}`,
          confirmedHuman: true,
          expectedSha256: targetArtifact?.sha256,
        }),
      }),
    );
    expect(roApproveRes.status).toBe(403);

    const humanApproveRes = await app.request(
      makeHumanStandardRequest("/bot/command", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          command: `/bot approve ${createBody.studio.id} ${targetArtifact?.id}`,
          confirmedHuman: true,
          expectedSha256: targetArtifact?.sha256,
          note: "사진 라이선스 원문 확인 완료",
        }),
      }),
    );
    expect(humanApproveRes.status).toBe(201);
    const approvedBody = (await humanApproveRes.json()) as {
      deliverable: {
        verified: boolean;
        signOffHistory: Array<{ reviewer: string; artifactSha256: string }>;
      };
    };
    expect(approvedBody.deliverable.verified).toBe(true);
    expect(approvedBody.deliverable.signOffHistory[0]?.reviewer).toBe("namdoo-verified");
    expect(approvedBody.deliverable.signOffHistory[0]?.artifactSha256).toBe(targetArtifact?.sha256);

    const badCommandRes = await app.request("/bot/command", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ command: "/bot create ../evil bad --unknown-flag=1" }),
    });
    expect(badCommandRes.status).toBe(400);
  });

  it("rejects path traversal, control chars, directory/file symlink escape, and verifies fchmodSync(0o600)", async () => {
    const home = makeTempHome();
    const outsideDir = makeTempHome();
    const outsideSecret = join(outsideDir, "secret.txt");
    writeFileSync(outsideSecret, "TOP_SECRET_VALUE", "utf8");

    const fchmodCalls: number[] = [];
    const store = new StudioStore({
      home,
      fsHooks: {
        fchmodSync: (fd, mode) => {
          fchmodCalls.push(mode);
          fchmodSync(fd, mode);
        },
      },
    });
    const app = createStudioRoutes({ store });
    if (process.platform !== "win32") {
      expect(fchmodCalls).toContain(0o600);
    }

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

    const htmlDeliverableRes = await app.request("/tpl-shorts-sketch/deliverables", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        filename: "report.html",
        kind: "report",
        mimeType: "text/html",
        contentBase64: Buffer.from("<script>alert(1)</script>").toString("base64"),
      }),
    });
    expect(htmlDeliverableRes.status).toBe(415);

    expect(() =>
      store.readContainedFile(["tpl-shorts-sketch", "artifacts"], "../catalog.json", 1024),
    ).toThrow();
    expect(() => store.readContainedFile(["..", "outside"], "secret.txt", 1024)).toThrow();
    expect(() =>
      store.readContainedFile(["nonexistent-studio", "artifacts"], "missing.md", 1024),
    ).toThrow(/not found/i);

    const nfdFilename = "기준서.md".normalize("NFD");
    const validRes = await app.request("/tpl-shorts-sketch/deliverables", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "art-safe-1",
        filename: nfdFilename,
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

    writeFileSync(artifactDiskPath, "# TAMPERED\n", "utf8");
    const tamperedReadRes = await app.request("/tpl-shorts-sketch/deliverables/art-safe-1/content");
    expect(tamperedReadRes.status).toBe(409);

    unlinkSync(artifactDiskPath);
    symlinkSync(outsideSecret, artifactDiskPath);
    const symlinkReadRes = await app.request("/tpl-shorts-sketch/deliverables/art-safe-1/content");
    expect(symlinkReadRes.status).toBe(400);

    const artifactsDir = join(home, "studios", "tpl-shorts-sketch", "artifacts");
    rmSync(artifactsDir, { recursive: true, force: true });
    symlinkSync(outsideDir, artifactsDir);
    const dirSymlinkWriteRes = await app.request("/tpl-shorts-sketch/deliverables", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "art-escape-dir",
        filename: "escape.md",
        kind: "spec",
        mimeType: "text/markdown",
        contentBase64: Buffer.from("nope").toString("base64"),
      }),
    });
    expect(dirSymlinkWriteRes.status).toBe(400);

    const symlinkHome = makeTempHome();
    symlinkSync(outsideDir, join(symlinkHome, "studios"));
    expect(() => new StudioStore({ home: symlinkHome })).toThrow();
  });

  it("rejects image/svg+xml, text/html, spoofed PNG headers, and oversized payloads while serving safe PNG/JPEG/WebP", async () => {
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

    for (const [id, filename, mimeType, bytes, ts] of [
      ["ev-png", "sheet-01.png", "image/png", PNG_1X1_BYTES, "0:05.8"],
      ["ev-jpg", "sheet-02.jpg", "image/jpeg", JPEG_MIN_BYTES, "34.301s seg 20"],
      ["ev-webp", "sheet-03.webp", "image/webp", WEBP_MIN_BYTES, "0:59.2"],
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
          timestampLabel: ts,
        }),
      });
      expect(okRes.status).toBe(201);
      const created = (await okRes.json()) as { evidence: { timestampLabel?: string } };
      expect(created.evidence.timestampLabel).toBe(ts);

      const contentRes = await app.request(`/tpl-shorts-sketch/evidence/${id}/content`);
      expect(contentRes.status).toBe(200);
      expect(contentRes.headers.get("content-type")).toBe(mimeType);
      expect(contentRes.headers.get("x-content-type-options")).toBe("nosniff");
      expect(contentRes.headers.get("content-security-policy")).toContain("sandbox");
      const received = Buffer.from(await contentRes.arrayBuffer());
      expect(received.equals(bytes)).toBe(true);
    }
  });

  it("enforces mobile:readonly strictly on REST mutations while allowing GET", async () => {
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

    for (const path of [
      "/",
      "/recipes",
      "/vault",
      "/tpl-shorts-sketch",
      "/tpl-shorts-sketch/sessions",
      "/tpl-shorts-sketch/deliverables",
      `/tpl-shorts-sketch/deliverables/${artifact.id}/content`,
      "/tpl-shorts-sketch/sessions/sess-ro/evidence",
    ]) {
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
        path: "/recipes/shorts-video-qa/clone",
        method: "POST",
        body: { name: "차단 복제" },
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
        body: { title: "차단 세션", model: "claude-sonnet-4-6", provider: "anthropic" },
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
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe(
        "mobile_scope_denied",
      );
    }
  });

  it("enforces atomic persist-before-commit on write failure and rejects oversized catalog before writing", () => {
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

    expect(() =>
      store.createSessionWithDeliverables(
        "tpl-shorts-sketch",
        {
          id: "sess-atomic-rollback",
          title: "원자적 롤백 세션",
          status: "running",
          model: "claude-sonnet-4-6",
          provider: "anthropic",
          effort: "medium",
          contextUsedPct: 10,
          activeCount: 1,
        },
        [
          {
            id: "art-atomic-1",
            filename: "기준표.md",
            kind: "spec",
            mimeType: "text/markdown",
            contentBase64: Buffer.from("criteria").toString("base64"),
          },
          {
            id: "art-atomic-2",
            filename: "진행.md",
            kind: "report",
            mimeType: "text/markdown",
            contentBase64: Buffer.from("progress").toString("base64"),
          },
        ],
      ),
    ).toThrow("Simulated ENOSPC");
    expect(store.listSessions("tpl-shorts-sketch")).toHaveLength(0);
    expect(store.listDeliverables()).toHaveLength(0);
    expect(
      existsSync(join(home, "studios", "tpl-shorts-sketch", "artifacts", "art-atomic-1.md")),
    ).toBe(false);
    expect(
      existsSync(join(home, "studios", "tpl-shorts-sketch", "artifacts", "art-atomic-2.md")),
    ).toBe(false);

    const leftoverTmps = readdirSync(join(home, "studios")).filter((f) => f.endsWith(".tmp"));
    expect(leftoverTmps).toEqual([]);

    const cappedHome = makeTempHome();
    const cappedStore = new StudioStore({ home: cappedHome, maxCatalogBytes: 4096 });
    expect(() =>
      cappedStore.createStudio({
        id: "huge-desc-studio",
        name: "용량 초과 스튜디오",
        category: "custom",
        description: "x".repeat(490),
        channelCount: 1,
        tags: Array.from({ length: 20 }, (_, i) => `tag-${i}-${"a".repeat(30)}`),
      }),
    ).toThrow(/exceeds maximum size/);
    expect(() => new StudioStore({ home: cappedHome, maxCatalogBytes: 4096 })).not.toThrow();
  });

  it("enforces human sign-off bound to sha256, rejects tampered verified catalog, blocks afRunId status mutations, and leaves .agent-flow untouched", async () => {
    const home = makeTempHome();
    const afLedgerDir = join(home, ".agent-flow");
    mkdirSync(afLedgerDir, { recursive: true });
    const sentinelPath = join(afLedgerDir, "sentinel.txt");
    writeFileSync(sentinelPath, "UNCHANGED_LEDGER_SENTINEL", "utf8");

    const store = new StudioStore({ home });
    const app = createStudioRoutes({ store });

    store.createSession("tpl-longform-docu", {
      id: "sess-af-linked",
      title: "AF 연결 세션",
      status: "running",
      model: "claude-sonnet-4-6",
      provider: "anthropic",
      effort: "medium",
      contextUsedPct: 20,
      activeCount: 1,
      afRunId: "run-01928374",
    });

    const afStatusMutation = await app.request("/tpl-longform-docu/sessions/sess-af-linked", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ status: "stopped" }),
    });
    expect(afStatusMutation.status).toBe(409);
    expect(((await afStatusMutation.json()) as { error: { code: string } }).error.code).toBe(
      "af_run_status_read_only",
    );

    const regRes = await app.request("/tpl-longform-docu/deliverables", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: "art-history",
        filename: "_게시이력.json",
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
        sha256: string;
      };
    };
    expect(regBody.deliverable.verified).toBe(false);
    expect(regBody.deliverable.verificationStatus).toBe("unverified");

    const unverifiedSignOffRes = await app.request(
      "/tpl-longform-docu/deliverables/art-history/sign-off",
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          decision: "approved",
          confirmedHuman: true,
          reviewer: "spoofed-human",
          expectedSha256: regBody.deliverable.sha256,
        }),
      },
    );
    expect(unverifiedSignOffRes.status).toBe(403);

    const missingConfirmRes = await app.request(
      makeHumanStandardRequest("/tpl-longform-docu/deliverables/art-history/sign-off", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          decision: "approved",
          reviewer: "namdoo",
          expectedSha256: regBody.deliverable.sha256,
        }),
      }),
    );
    expect(missingConfirmRes.status).toBe(400);

    const botHeaderRes = await app.request(
      makeHumanStandardRequest("/tpl-longform-docu/deliverables/art-history/sign-off", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "x-studio-actor-kind": "bot",
        },
        body: JSON.stringify({
          decision: "approved",
          confirmedHuman: true,
          reviewer: "auto-bot",
          expectedSha256: regBody.deliverable.sha256,
        }),
      }),
    );
    expect(botHeaderRes.status).toBe(403);

    const wrongShaRes = await app.request(
      makeHumanStandardRequest("/tpl-longform-docu/deliverables/art-history/sign-off", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          decision: "approved",
          confirmedHuman: true,
          reviewer: "namdoo",
          expectedSha256: "f".repeat(64),
        }),
      }),
    );
    expect(wrongShaRes.status).toBe(409);

    const recheckRes = await app.request(
      makeHumanStandardRequest("/tpl-longform-docu/deliverables/art-history/sign-off", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          decision: "recheck_requested",
          confirmedHuman: true,
          reviewer: "namdoo",
          recheckReason: "2번 클립 출처 링크 누락",
        }),
      }),
    );
    expect(recheckRes.status).toBe(200);
    expect(store.getStudio("tpl-longform-docu").deliverables[0]?.verified).toBe(false);

    const approveRes = await app.request(
      makeHumanStandardRequest("/tpl-longform-docu/deliverables/art-history/sign-off", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          decision: "approved",
          confirmedHuman: true,
          reviewer: "ignored-spoofed-name",
          expectedSha256: regBody.deliverable.sha256,
          note: "음원 라이선스 및 출처 직접 확인 완료",
        }),
      }),
    );
    expect(approveRes.status).toBe(200);
    const approveBody = (await approveRes.json()) as {
      deliverable: {
        verified: boolean;
        verificationStatus: string;
        unverifiedReason: string | null;
        signOffHistory: Array<{
          reviewer: string;
          artifactSha256: string;
          confirmedHuman: boolean;
        }>;
      };
    };
    expect(approveBody.deliverable.verified).toBe(true);
    expect(approveBody.deliverable.verificationStatus).toBe("verified");
    expect(approveBody.deliverable.unverifiedReason).toBeNull();
    expect(approveBody.deliverable.signOffHistory.at(-1)?.reviewer).toBe("namdoo-verified");
    expect(approveBody.deliverable.signOffHistory.at(-1)?.artifactSha256).toBe(
      regBody.deliverable.sha256,
    );

    const catalogFile = join(home, "studios", "catalog.json");
    const tampered = JSON.parse(readFileSync(catalogFile, "utf8")) as {
      deliverables: Array<{ signOffHistory: unknown[] }>;
    };
    if (tampered.deliverables[0]) {
      tampered.deliverables[0].signOffHistory = [];
    }
    writeFileSync(catalogFile, JSON.stringify(tampered), "utf8");
    expect(() => new StudioStore({ home })).toThrow(/schema validation/);

    expect(readdirSync(afLedgerDir)).toEqual(["sentinel.txt"]);
    expect(readFileSync(sentinelPath, "utf8")).toBe("UNCHANGED_LEDGER_SENTINEL");
  });
});
