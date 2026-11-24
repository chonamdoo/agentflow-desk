import { createHash } from "node:crypto";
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
import { BotRecipeCatalog, type PortableBotRecipeBundle } from "../src/studios/bot-recipes";
import { createStudioRoutes } from "../src/studios/studio-routes";
import {
  type StudioBackupBundle,
  StudioStore,
  verifyBackupManifest,
} from "../src/studios/studio-store";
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
            kind: "criteria",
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
            kind: "criteria",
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
          kind: "criteria",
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
        kind: "criteria",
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
        kind: "criteria",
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
          kind: "criteria",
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
        kind: "criteria",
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
            kind: "criteria",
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

  it("exports sanitized portable bot recipes, fails closed on secrets, validates import strictly, and enforces mobile:readonly 403", async () => {
    const homeA = makeTempHome();
    const storeA = new StudioStore({ home: homeA });
    const recipesA = new BotRecipeCatalog({ store: storeA });
    const appA = createStudioRoutes({ store: storeA, recipes: recipesA });

    storeA.createStudio({
      id: "acme-internal-hub",
      name: "사내 캠페인 허브",
      category: "sns_marketing",
      description: "내부 캠페인 운영 스튜디오",
      channelCount: 2,
      tags: ["internal"],
    });

    const localEndpoint = ["http:", "", "localhost:4123/hooks/render"].join("/");
    const lanEndpoint = ["http:", "", "192.168.10.22:8080/api"].join("/");
    const wsLocal = ["ws:", "", "127.0.0.1:9000/stream"].join("/");
    const ipv6LinkLocal = ["http:", "", "[fe80::1]:8080/metrics"].join("/");
    const cgnatEndpoint = ["http:", "", "100.64.0.12/internal"].join("/");
    const publicDocs = ["https:", "", "docs.example.com/guide"].join("/");
    const rawRecipe = recipesA.createCustomRecipe({
      id: "portable-source-recipe",
      name: "로컬 경로 포함 레시피 acme-internal-hub",
      category: "shorts",
      description: `산출물 폴더 /Users/alice/work/shorts 및 C:\\Users\\alice\\Videos\\clip.mp4 및 D:/work/out.mp4 에서 ${localEndpoint} 호출 (${publicDocs} 참고)`,
      targetPlatforms: ["youtube_shorts"],
      locales: ["ko"],
      pipelineStages: [
        "스카우트 /private/tmp/cache $HOME/notes.md",
        "검수 tpl-shorts-sketch art-direction studio-quality ev-charging",
      ],
      criteriaMarkdown: [
        `참고: ${lanEndpoint} ${wsLocal} ${ipv6LinkLocal} ${cgnatEndpoint} localhost:3000`,
        `세션 sess-abcdef123456 스튜디오 acme-internal-hub`,
        `경로 /Users/alice/docs/guide.md /root/.ssh/id_rsa %USERPROFILE%\\draft.txt`,
        `Basic Configuration 과 ${publicDocs} 는 유지`,
      ].join("\n"),
      artifactTemplates: [
        {
          filename: "acme-internal-hub-기준표.md",
          kind: "criteria",
          mimeType: "text/markdown",
          initialContent: `기준서: C:\\Studio\\assets\\lut.cube 및 ${localEndpoint}`,
          unverifiedReason: "스튜디오 tpl-shorts-sketch 경로 /Users/alice/raw 미검증",
        },
      ],
      qaChecks: ["경로 /home/ops/out.mp4 노출 금지"],
    });

    const exportRes = await appA.request(`/recipes/${rawRecipe.id}/export`, { method: "POST" });
    expect(exportRes.status).toBe(200);
    const { bundle } = (await exportRes.json()) as { bundle: PortableBotRecipeBundle };
    expect(bundle.kind).toBe("agentflow.studio.bot_recipe");
    expect(bundle.redactions).toEqual({ localPaths: 11, privateUrls: 7, studioIds: 6 });

    const exportedText = JSON.stringify(bundle);
    expect(exportedText).not.toContain("/Users/alice");
    expect(exportedText).not.toContain("C:\\\\Users\\\\alice");
    expect(exportedText).not.toContain("C:\\\\Studio");
    expect(exportedText).not.toContain("D:/work/out.mp4");
    expect(exportedText).not.toContain("/private/tmp");
    expect(exportedText).not.toContain("/home/ops");
    expect(exportedText).not.toContain("/root/.ssh");
    expect(exportedText).not.toContain("$HOME/notes.md");
    expect(exportedText).not.toContain("USERPROFILE");
    expect(exportedText).not.toContain("localhost:4123");
    expect(exportedText).not.toContain("localhost:3000");
    expect(exportedText).not.toContain("192.168.10.22");
    expect(exportedText).not.toContain("127.0.0.1:9000");
    expect(exportedText).not.toContain("fe80::1");
    expect(exportedText).not.toContain("100.64.0.12");
    expect(exportedText).not.toContain("acme-internal-hub");
    expect(exportedText).not.toContain("tpl-shorts-sketch");
    expect(exportedText).not.toContain("sess-abcdef123456");
    expect(bundle.recipe.artifactTemplates[0]?.filename).toBe("studio-기준표.md");
    expect(exportedText).toContain(publicDocs);
    expect(exportedText).toContain("art-direction");
    expect(exportedText).toContain("studio-quality");
    expect(exportedText).toContain("ev-charging");
    expect(exportedText).toContain("Basic Configuration");
    expect(exportedText).toContain("<LOCAL_PATH>");
    expect(exportedText).toContain("<PRIVATE_URL>");
    expect(exportedText).toContain("<STUDIO_ID>");

    recipesA.createCustomRecipe({
      id: "overflow-recipe",
      name: `${"a".repeat(115)} ~/a`,
      category: "custom",
      description: "near max name length",
      targetPlatforms: ["web"],
      locales: ["en"],
      pipelineStages: ["run"],
      criteriaMarkdown: "# criteria",
      artifactTemplates: [
        {
          filename: "note.md",
          kind: "report",
          mimeType: "text/markdown",
          initialContent: "# note",
          unverifiedReason: "pending",
        },
      ],
      qaChecks: ["check"],
    });
    const overflowExport = await appA.request("/recipes/overflow-recipe/export", {
      method: "POST",
    });
    expect(overflowExport.status).toBe(400);
    expect(((await overflowExport.json()) as { error: { code: string } }).error.code).toBe(
      "recipe_sanitization_overflow",
    );

    const pgCredUrl = ["postgres:", "", "admin:pw@db.example.com/prod"].join("/");
    const redisCredUrl = ["redis:", "", ":pw@10.0.0.5:6379"].join("/");
    const secretSamples = [
      { id: "sec-ghp", text: `token ghp_${"A1b2C3d4E5f6G7h8I9j0K1l2"}` },
      { id: "sec-ghpat", text: `token github_pat_${"A1b2C3d4E5f6G7h8I9j0K1l2"}` },
      { id: "sec-glpat", text: `token glpat-${"A1b2C3d4E5f6G7h8I9j0"}` },
      { id: "sec-sk", text: `key sk-${"proj1234567890abcdefghij"}` },
      { id: "sec-stripe", text: `key sk_live_${"1234567890abcdef1234"}` },
      { id: "sec-xai", text: `key xai-${"1234567890abcdefghijklmn"}` },
      { id: "sec-akia", text: "aws AKIAIOSFODNN7EXAMPLE" },
      { id: "sec-asia", text: "aws ASIAIOSFODNN7EXAMPLE" },
      { id: "sec-gapi", text: `google AIza${"SyD-1234567890abcdefghijklmnopqrstu"}` },
      { id: "sec-hf", text: `hf hf_${"AbCdEfGhIjKlMnOpQrStUvWx"}` },
      { id: "sec-npm", text: `npm npm_${"AbCdEfGhIjKlMnOpQrStUvWx"}` },
      { id: "sec-pem", text: "-----BEGIN RSA PRIVATE KEY-----\nMIIE..." },
      {
        id: "sec-jwt",
        text: "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
      },
      { id: "sec-bearer", text: "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload" },
      { id: "sec-basic", text: "Authorization: Basic dXNlcjpwYXNzMTIz" },
      { id: "sec-slack", text: "slack xoxb-1234567890-abcdefghij" },
      { id: "sec-pg", text: `db ${pgCredUrl}` },
      { id: "sec-redis", text: `cache ${redisCredUrl}` },
    ];
    for (const sample of secretSamples) {
      recipesA.createCustomRecipe({
        id: sample.id,
        name: `Secret ${sample.id}`,
        category: "custom",
        description: "contains secret token",
        targetPlatforms: ["web"],
        locales: ["en"],
        pipelineStages: ["run"],
        criteriaMarkdown: sample.text,
        artifactTemplates: [
          {
            filename: "note.md",
            kind: "report",
            mimeType: "text/markdown",
            initialContent: "# note",
            unverifiedReason: "pending",
          },
        ],
        qaChecks: ["check"],
      });
      const failExport = await appA.request(`/recipes/${sample.id}/export`, { method: "POST" });
      expect(failExport.status).toBe(400);
      expect(((await failExport.json()) as { error: { code: string } }).error.code).toBe(
        "recipe_secret_detected",
      );
    }

    const homeB = makeTempHome();
    const storeB = new StudioStore({ home: homeB });
    const recipesB = new BotRecipeCatalog({ store: storeB });
    const appB = createStudioRoutes({ store: storeB, recipes: recipesB });

    const readonlyImport = await appB.request(
      makeReadonlyRequest("/recipes/import", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ bundle, id: "imported-ro" }),
      }),
    );
    expect(readonlyImport.status).toBe(403);

    const readonlyExport = await appA.request(
      makeReadonlyRequest(`/recipes/${rawRecipe.id}/export`, { method: "POST" }),
    );
    expect(readonlyExport.status).toBe(403);

    const extraFieldImport = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        ...bundle,
        recipe: { ...bundle.recipe, studioId: "tpl-shorts-sketch" },
      }),
    });
    expect(extraFieldImport.status).toBe(400);

    const tamperedBundle: PortableBotRecipeBundle = {
      ...structuredClone(bundle),
      recipe: {
        ...structuredClone(bundle.recipe),
        description: `${bundle.recipe.description} tampered`,
      },
    };
    const tamperedRes = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ bundle: tamperedBundle }),
    });
    expect(tamperedRes.status).toBe(409);
    expect(((await tamperedRes.json()) as { error: { code: string } }).error.code).toBe(
      "recipe_integrity_mismatch",
    );

    const secretImportPayload = {
      ...structuredClone(bundle.recipe),
      criteriaMarkdown: `leaked ${pgCredUrl}`,
    };
    const secretImportBundle: PortableBotRecipeBundle = {
      ...structuredClone(bundle),
      recipe: secretImportPayload,
      sha256: createHash("sha256")
        .update(JSON.stringify(secretImportPayload), "utf8")
        .digest("hex"),
    };
    const secretImportRes = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(secretImportBundle),
    });
    expect(secretImportRes.status).toBe(400);
    expect(((await secretImportRes.json()) as { error: { code: string } }).error.code).toBe(
      "recipe_secret_detected",
    );

    const secretOverrideIdRes = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ bundle, id: `sk-proj-${"1234567890abcdef1234"}` }),
    });
    expect(secretOverrideIdRes.status).toBe(400);
    expect(((await secretOverrideIdRes.json()) as { error: { code: string } }).error.code).toBe(
      "recipe_secret_detected",
    );

    const secretOverrideNameRes = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ bundle, name: `name xai-${"1234567890abcdefghij"}` }),
    });
    expect(secretOverrideNameRes.status).toBe(400);

    const imdsUrl = ["http:", "", "169.254.169.254/latest/meta-data"].join("/");
    const unsanitizedPayload = {
      ...structuredClone(bundle.recipe),
      description: `metadata ${imdsUrl}`,
    };
    const unsanitizedBundle: PortableBotRecipeBundle = {
      ...structuredClone(bundle),
      recipe: unsanitizedPayload,
      sha256: createHash("sha256").update(JSON.stringify(unsanitizedPayload), "utf8").digest("hex"),
    };
    const unsanitizedImportRes = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(unsanitizedBundle),
    });
    expect(unsanitizedImportRes.status).toBe(400);
    expect(((await unsanitizedImportRes.json()) as { error: { code: string } }).error.code).toBe(
      "recipe_unsanitized_content",
    );

    const importRes = await appB.request("/recipes/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ bundle, id: "imported-clean-recipe" }),
    });
    expect(importRes.status).toBe(201);
    const { recipe: imported } = (await importRes.json()) as {
      recipe: { id: string; isBuiltIn: boolean; description: string };
    };
    expect(imported.id).toBe("imported-clean-recipe");
    expect(imported.isBuiltIn).toBe(false);
    expect(imported.description).toContain("<LOCAL_PATH>");

    const reloadedRecipesB = new BotRecipeCatalog({ store: new StudioStore({ home: homeB }) });
    expect(reloadedRecipesB.getRecipe("imported-clean-recipe").id).toBe("imported-clean-recipe");
  });

  it("exports deterministic SHA-256 backup manifests and catches 1-byte corruption, path escapes, scope violations, smuggled/missing/invalid files, symlinks, and readonly/size limits", async () => {
    const home = makeTempHome();
    const afLedgerDir = join(home, ".agent-flow");
    mkdirSync(afLedgerDir, { recursive: true });
    writeFileSync(join(afLedgerDir, "ledger.txt"), "LEDGER_INTACT", "utf8");

    const store = new StudioStore({ home, now: () => new Date("2026-11-24T01:00:00.000Z") });
    const recipes = new BotRecipeCatalog({ store });
    const app = createStudioRoutes({ store, recipes, maxBackupVerifyBodyBytes: 256 * 1024 });

    const session = store.createSession("tpl-shorts-sketch", {
      id: "sess-backup-1",
      title: "백업 대상 세션",
      status: "running",
      model: "claude-sonnet-4-6",
      provider: "anthropic",
      effort: "medium",
      contextUsedPct: 12,
      activeCount: 1,
    });
    const deliverable = store.registerDeliverable("tpl-shorts-sketch", {
      id: "art-backup-1",
      sessionId: session.id,
      filename: "기준표.md",
      kind: "criteria",
      mimeType: "text/markdown",
      contentBase64: Buffer.from("# backup test content\n", "utf8").toString("base64"),
      unverifiedReason: "검수 대기",
    });
    store.attachVisualEvidence("tpl-shorts-sketch", session.id, {
      id: "ev-backup-1",
      filename: "frame-01.png",
      mimeType: "image/png",
      dataBase64: PNG_1X1_BYTES.toString("base64"),
    });
    recipes.createCustomRecipe({
      id: "backup-custom-recipe",
      name: "백업용 커스텀 레시피",
      category: "custom",
      description: "백업 포함 검증",
      targetPlatforms: ["web"],
      locales: ["ko"],
      pipelineStages: ["준비"],
      criteriaMarkdown: "# 기준",
      artifactTemplates: [
        {
          filename: "out.md",
          kind: "report",
          mimeType: "text/markdown",
          initialContent: "init",
          unverifiedReason: "pending",
        },
      ],
      qaChecks: ["체크"],
    });

    const recomputeManifest = (b: StudioBackupBundle): StudioBackupBundle => {
      b.files.sort((a, c) =>
        a.relativePath < c.relativePath ? -1 : a.relativePath > c.relativePath ? 1 : 0,
      );
      b.fileCount = b.files.length;
      b.totalBytes = b.files.reduce((sum, f) => sum + f.sizeBytes, 0);
      b.manifestSha256 = createHash("sha256")
        .update(
          JSON.stringify({
            schema: 1,
            kind: "agentflow.studio.backup_manifest",
            scopeStudioId: b.scopeStudioId,
            files: b.files.map((f) => ({
              relativePath: f.relativePath,
              sizeBytes: f.sizeBytes,
              sha256: f.sha256,
            })),
          }),
          "utf8",
        )
        .digest("hex");
      return b;
    };

    const readonlyBackupGet = await app.request(makeReadonlyRequest("/backup/manifest"));
    expect(readonlyBackupGet.status).toBe(403);
    const standardMobileBackupGet = await app.request(makeHumanStandardRequest("/backup/manifest"));
    expect(standardMobileBackupGet.status).toBe(403);
    const readonlyBackupVerify = await app.request(
      makeReadonlyRequest("/backup/verify", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({}),
      }),
    );
    expect(readonlyBackupVerify.status).toBe(403);

    const fullRes1 = await app.request("/backup/manifest");
    expect(fullRes1.status).toBe(200);
    const { bundle: fullBundle1 } = (await fullRes1.json()) as { bundle: StudioBackupBundle };
    const freshStoreLaterClock = new StudioStore({
      home,
      now: () => new Date("2026-11-25T12:00:00.000Z"),
    });
    const fullBundle2 = freshStoreLaterClock.exportBackupManifest();
    expect(fullBundle1.manifestSha256).toBe(fullBundle2.manifestSha256);
    expect(fullBundle1.createdAt).not.toBe(fullBundle2.createdAt);
    expect(fullBundle1.files.map((f) => f.relativePath)).toContain("bot-recipes.json");
    expect(fullBundle1.files.map((f) => f.relativePath)).toContain(
      `tpl-shorts-sketch/artifacts/${deliverable.storageKey}`,
    );

    const verifyFullRes = await app.request("/backup/verify", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(fullBundle1),
    });
    expect(verifyFullRes.status).toBe(200);
    expect(
      ((await verifyFullRes.json()) as { verification: { valid: boolean } }).verification.valid,
    ).toBe(true);

    const oversizedVerifyRes = await app.request("/backup/verify", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ pad: "x".repeat(300 * 1024) }),
    });
    expect(oversizedVerifyRes.status).toBe(413);

    const chunkPayload = new Uint8Array(64 * 1024).fill(0x61);
    let sentChunks = 0;
    const oversizedStream = new ReadableStream<Uint8Array>({
      pull(controller) {
        if (sentChunks >= 6) {
          controller.close();
          return;
        }
        sentChunks += 1;
        controller.enqueue(chunkPayload);
      },
    });
    const chunkedVerifyReq = new Request(`${LOCAL_ORIGIN}/backup/verify`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: oversizedStream,
      duplex: "half",
    } as RequestInit);
    const chunkedVerifyRes = await app.request(chunkedVerifyReq);
    expect(chunkedVerifyRes.status).toBe(413);

    const scopedRes = await app.request("/backup/manifest?studioId=tpl-shorts-sketch");
    expect(scopedRes.status).toBe(200);
    const { bundle: scopedBundle } = (await scopedRes.json()) as { bundle: StudioBackupBundle };
    expect(scopedBundle.scopeStudioId).toBe("tpl-shorts-sketch");
    expect(verifyBackupManifest(scopedBundle).valid).toBe(true);

    const flippedByteBundle = structuredClone(scopedBundle);
    const artEntry = flippedByteBundle.files.find((f) => f.relativePath.includes("/artifacts/"));
    expect(artEntry).toBeDefined();
    if (artEntry) {
      const buf = Buffer.from(artEntry.contentBase64, "base64");
      buf[0] = (buf[0] ?? 0) ^ 0x01;
      artEntry.contentBase64 = buf.toString("base64");
    }
    const flippedRes = await app.request("/backup/verify", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(flippedByteBundle),
    });
    expect(flippedRes.status).toBe(422);
    const flippedBody = (await flippedRes.json()) as {
      verification: { valid: boolean; errors: Array<{ code: string }> };
    };
    expect(flippedBody.verification.valid).toBe(false);
    expect(flippedBody.verification.errors.some((e) => e.code === "file_sha256_mismatch")).toBe(
      true,
    );

    const recomputedTamper = structuredClone(scopedBundle);
    const tamperEntry = recomputedTamper.files.find((f) => f.relativePath.includes("/artifacts/"));
    if (tamperEntry) {
      const altered = Buffer.from("recomputed-tamper", "utf8");
      tamperEntry.contentBase64 = altered.toString("base64");
      tamperEntry.sizeBytes = altered.length;
      tamperEntry.sha256 = createHash("sha256").update(altered).digest("hex");
    }
    recomputeManifest(recomputedTamper);
    expect(
      verifyBackupManifest(recomputedTamper).errors.some(
        (e) => e.code === "referenced_file_sha256_mismatch",
      ),
    ).toBe(true);

    const missingRefBundle = structuredClone(scopedBundle);
    missingRefBundle.files = missingRefBundle.files.filter(
      (f) => !f.relativePath.includes("/artifacts/"),
    );
    recomputeManifest(missingRefBundle);
    expect(
      verifyBackupManifest(missingRefBundle).errors.some(
        (e) => e.code === "missing_referenced_file",
      ),
    ).toBe(true);

    const missingCatalogBundle = structuredClone(scopedBundle);
    missingCatalogBundle.files = missingCatalogBundle.files.filter(
      (f) => f.relativePath !== "catalog.json",
    );
    recomputeManifest(missingCatalogBundle);
    expect(
      verifyBackupManifest(missingCatalogBundle).errors.some((e) => e.code === "missing_catalog"),
    ).toBe(true);

    const badRecipesBundle = structuredClone(fullBundle1);
    const recFile = badRecipesBundle.files.find((f) => f.relativePath === "bot-recipes.json");
    if (recFile) {
      const garbage = Buffer.from("{not-valid-json", "utf8");
      recFile.contentBase64 = garbage.toString("base64");
      recFile.sizeBytes = garbage.length;
      recFile.sha256 = createHash("sha256").update(garbage).digest("hex");
    }
    recomputeManifest(badRecipesBundle);
    expect(
      verifyBackupManifest(badRecipesBundle).errors.some((e) => e.code === "invalid_recipes"),
    ).toBe(true);

    const danglingSessionCatalog = structuredClone(scopedBundle);
    const catEntry = danglingSessionCatalog.files.find((f) => f.relativePath === "catalog.json");
    if (catEntry) {
      const parsedCat = JSON.parse(Buffer.from(catEntry.contentBase64, "base64").toString("utf8"));
      parsedCat.deliverables[0].sessionId = "sess-does-not-exist";
      const nextCatBytes = Buffer.from(JSON.stringify(parsedCat), "utf8");
      catEntry.contentBase64 = nextCatBytes.toString("base64");
      catEntry.sizeBytes = nextCatBytes.length;
      catEntry.sha256 = createHash("sha256").update(nextCatBytes).digest("hex");
    }
    recomputeManifest(danglingSessionCatalog);
    expect(
      verifyBackupManifest(danglingSessionCatalog).errors.some((e) => e.code === "invalid_catalog"),
    ).toBe(true);

    const badBase64Bundle = structuredClone(scopedBundle);
    if (badBase64Bundle.files[0]) {
      badBase64Bundle.files[0].contentBase64 = "AB==";
    }
    expect(
      verifyBackupManifest(badBase64Bundle).errors.some((e) => e.code === "invalid_base64"),
    ).toBe(true);

    const dupAndUnsorted = structuredClone(scopedBundle);
    if (dupAndUnsorted.files[0]) {
      dupAndUnsorted.files.push(structuredClone(dupAndUnsorted.files[0]));
      dupAndUnsorted.fileCount = dupAndUnsorted.files.length;
    }
    const dupRes = verifyBackupManifest(dupAndUnsorted);
    expect(dupRes.errors.some((e) => e.code === "duplicate_path")).toBe(true);
    expect(dupRes.errors.some((e) => e.code === "unsorted_manifest")).toBe(true);

    const badRootBundle = {
      ...structuredClone(scopedBundle),
      manifestSha256: `${scopedBundle.manifestSha256.slice(0, 63)}${scopedBundle.manifestSha256.endsWith("0") ? "1" : "0"}`,
    };
    const badRootResult = verifyBackupManifest(badRootBundle);
    expect(badRootResult.valid).toBe(false);
    expect(badRootResult.errors.some((e) => e.code === "manifest_sha256_mismatch")).toBe(true);

    for (const badPath of [
      "../etc/passwd",
      "/etc/passwd",
      "tpl-shorts-sketch/artifacts/../../evil.txt",
      ".agent-flow/ledger.json",
      "C:\\Windows\\win.ini",
      "tpl-shorts-sketch/artifacts/.hidden",
      "catalog.json/",
      "tpl-shorts-sketch/ARTIFACTS/a.md",
      "tpl-shorts-sketch/artifacts/UpperCase.md",
      "tpl-shorts-sketch/artifacts/bi\u202edi.md",
    ]) {
      const escapeBundle = structuredClone(scopedBundle);
      const payload = Buffer.from("x", "utf8");
      escapeBundle.files.push({
        relativePath: badPath,
        sizeBytes: payload.length,
        sha256: createHash("sha256").update(payload).digest("hex"),
        contentBase64: payload.toString("base64"),
      });
      escapeBundle.fileCount = escapeBundle.files.length;
      escapeBundle.totalBytes += payload.length;
      const escapeResult = verifyBackupManifest(escapeBundle);
      expect(escapeResult.valid).toBe(false);
      expect(escapeResult.errors.some((e) => e.code === "path_escape")).toBe(true);
    }

    const crossScopeBundle = structuredClone(scopedBundle);
    const foreignBytes = Buffer.from("foreign", "utf8");
    crossScopeBundle.files.push({
      relativePath: "tpl-longform-docu/artifacts/art-foreign.md",
      sizeBytes: foreignBytes.length,
      sha256: createHash("sha256").update(foreignBytes).digest("hex"),
      contentBase64: foreignBytes.toString("base64"),
    });
    recomputeManifest(crossScopeBundle);
    const crossScopeResult = verifyBackupManifest(crossScopeBundle);
    expect(crossScopeResult.valid).toBe(false);
    expect(crossScopeResult.errors.some((e) => e.code === "scope_violation")).toBe(true);

    const smuggledBundle = structuredClone(scopedBundle);
    const smuggledBytes = Buffer.from("smuggled", "utf8");
    smuggledBundle.files.push({
      relativePath: "tpl-shorts-sketch/artifacts/art-smuggled.md",
      sizeBytes: smuggledBytes.length,
      sha256: createHash("sha256").update(smuggledBytes).digest("hex"),
      contentBase64: smuggledBytes.toString("base64"),
    });
    recomputeManifest(smuggledBundle);
    const smuggledResult = verifyBackupManifest(smuggledBundle);
    expect(smuggledResult.valid).toBe(false);
    expect(smuggledResult.errors.some((e) => e.code === "unreferenced_file")).toBe(true);

    const recipesDiskPath = join(home, "studios", "bot-recipes.json");
    const outsideTarget = join(home, "outside.json");
    writeFileSync(outsideTarget, "{}", "utf8");
    unlinkSync(recipesDiskPath);
    symlinkSync(outsideTarget, recipesDiskPath);
    expect(() => store.exportBackupManifest()).toThrow(/symbolic link/);
    unlinkSync(recipesDiskPath);

    const artifactDiskPath = join(
      home,
      "studios",
      "tpl-shorts-sketch",
      "artifacts",
      deliverable.storageKey,
    );
    writeFileSync(artifactDiskPath, "CORRUPTED_ON_DISK", "utf8");
    expect(() => store.exportBackupManifest("tpl-shorts-sketch")).toThrow(/SHA-256 integrity/);

    expect(readFileSync(join(afLedgerDir, "ledger.txt"), "utf8")).toBe("LEDGER_INTACT");
  });
});
