import { describe, expect, it } from "vitest";
import {
  assertNoPlaintextSecrets,
  SECRET_INGRESS_REJECTION_REASON,
  SecretIngressError,
  type SecretIngressInput,
  scanIngressForSecrets,
} from "../src/security/secret-ingress-guard";
import { ServiceError } from "../src/services/errors";
import {
  buildDiffWalkthrough,
  classifyDiffPathRisk,
  DEFAULT_SPLIT_MAX_FILES,
  DEFAULT_SPLIT_MAX_LOC,
  parseGitDiffNumstat,
} from "../src/services/file-review/diff-walkthrough";

function makeSyntheticToken(prefix: string, body: string): string {
  return `${prefix}${body}`;
}

describe("P0-A2 secret-ingress-guard", () => {
  it("detects every required high-confidence credential pattern and never echoes raw secrets", () => {
    const ghp = makeSyntheticToken("ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789");
    const finePat = makeSyntheticToken("github_pat_", "11AAABBBCCC_0123456789abcdefGHIJKL");
    const skKey = makeSyntheticToken("sk-proj-", "9876543210abcdefghijklmnopQRSTUV");
    const xaiKey = makeSyntheticToken("xai-", "zyxwvutsrqponmlkjihgfedcba01234567");
    const awsKey = makeSyntheticToken("AKIA", "IOSFODNN7EXAMPLE");
    const pemHeader = "-----BEGIN RSA PRIVATE KEY-----";
    const pemFooter = "-----END RSA PRIVATE KEY-----";
    const pemKey = `${pemHeader}\nMIIEpAIBAAKCAQEAtestbody1234567890\n${pemFooter}`;
    const bearerRaw = makeSyntheticToken("Bearer ", "tok_live_abcdefghijklmnopqrstuvwxyz1234");
    const jwtRaw = [
      "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
      "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
      "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
    ].join(".");

    const cases: readonly {
      readonly name: string;
      readonly secret: string;
      readonly kind: string;
    }[] = [
      { name: "ghp", secret: ghp, kind: "github_pat_classic" },
      { name: "github_pat", secret: finePat, kind: "github_pat_fine_grained" },
      { name: "sk", secret: skKey, kind: "api_secret_key" },
      { name: "xai", secret: xaiKey, kind: "xai_api_key" },
      { name: "aws", secret: awsKey, kind: "aws_access_key_id" },
      { name: "pem", secret: pemKey, kind: "pem_private_key" },
      { name: "bearer", secret: bearerRaw, kind: "bearer_token" },
      { name: "jwt", secret: jwtRaw, kind: "jwt_token" },
    ];

    for (const testCase of cases) {
      const payload = `please deploy using ${testCase.secret} right now`;
      const result = scanIngressForSecrets({ text: payload });
      expect(result.allowed, testCase.name).toBe(false);
      expect(result.rejectionReason).toBe(SECRET_INGRESS_REJECTION_REASON);
      expect(result.matches.length).toBeGreaterThanOrEqual(1);
      expect(result.matches[0]?.kind).toBe(testCase.kind);
      expect(result.matches[0]?.source).toBe("text");
      expect(result.matches[0]?.redacted).toBe(`[redacted:${testCase.kind}]`);
      expect(result.redactedText).not.toContain(testCase.secret);
      expect(JSON.stringify(result)).not.toContain(testCase.secret);

      let thrown: unknown;
      try {
        assertNoPlaintextSecrets({ text: payload });
      } catch (err) {
        thrown = err;
      }
      expect(thrown).toBeInstanceOf(SecretIngressError);
      const secErr = thrown as SecretIngressError;
      expect(secErr.status).toBe(400);
      expect(secErr.code).toBe("plaintext_secret_rejected");
      expect(secErr.message).toBe(SECRET_INGRESS_REJECTION_REASON);
      expect(JSON.stringify(secErr.toJSON())).not.toContain(testCase.secret);
      expect(secErr.message).not.toContain(testCase.secret);
    }
  });

  it("matches known vault secrets in text, string attachments, binary attachments, and attachment names without leaking them", () => {
    const knownSecret = "vault-prod-pass-948271";
    const binaryBytes = new TextEncoder().encode(`token=${knownSecret}\n`);
    const result = scanIngressForSecrets(
      {
        text: `copied ${knownSecret} here`,
        attachments: [
          { name: `notes-${knownSecret}.txt`, content: "harmless body" },
          { name: "env.bin", content: binaryBytes, mimeType: "application/octet-stream" },
        ],
      },
      { knownSecrets: [knownSecret, "ab"] },
    );

    expect(result.allowed).toBe(false);
    expect(result.matches).toHaveLength(3);
    expect(result.matches.map((m) => m.source)).toEqual([
      "text",
      "attachment_name",
      "attachment_content",
    ]);
    expect(result.matches[1]?.attachmentName).toBe("notes-[redacted:known_vault_secret].txt");
    expect(JSON.stringify(result)).not.toContain(knownSecret);
  });

  it("allows benign prose, short identifiers, hyphenated words, and documentation examples", () => {
    const benignInputs: readonly SecretIngressInput[] = [
      { text: "Please run Bearer auth flow with a short placeholder token like Bearer <token>." },
      { text: "Task identifier task-sk-very-long-hyphenated-branch-name-1234567890 is ready." },
      { text: "Our AWS prefix AKIA is documented in Vault setup docs without an actual key." },
      { text: "Discuss github_pat_short and sk-dev-local flags in plain prose." },
      {
        text: "Clean text",
        attachments: [{ name: "report.md", content: "All metrics green: 100% pass." }],
      },
    ];

    for (const input of benignInputs) {
      const res = scanIngressForSecrets(input, { knownSecrets: ["actual-vault-secret-999"] });
      expect(res.allowed).toBe(true);
      expect(res.rejectionReason).toBeNull();
      expect(res.matches).toHaveLength(0);
      expect(() => assertNoPlaintextSecrets(input)).not.toThrow();
    }
  });

  it("fails closed on oversized payloads, excessive attachments, and invalid options", () => {
    expect(() =>
      scanIngressForSecrets({ text: "x".repeat(128) }, { maxTotalScanBytes: 64 }),
    ).toThrow(ServiceError);
    expect(() =>
      scanIngressForSecrets(
        {
          attachments: [
            { name: "a.txt", content: "1" },
            { name: "b.txt", content: "2" },
          ],
        },
        { maxAttachments: 1 },
      ),
    ).toThrow(ServiceError);
    expect(() => scanIngressForSecrets({ text: "ok" }, { minKnownSecretLength: 2 })).toThrow(
      ServiceError,
    );
  });

  it("is strictly idempotent across repeated invocations", () => {
    const secret = makeSyntheticToken("xai-", "11223344556677889900aabbccddeeff");
    const first = scanIngressForSecrets({ text: `key=${secret}` });
    const second = scanIngressForSecrets({ text: `key=${secret}` });
    expect(JSON.stringify(first)).toBe(JSON.stringify(second));
  });

  it("disable-to-fail falsifier: bypassing the guard allows plaintext secrets through whereas active guard rejects", () => {
    const leaked = makeSyntheticToken("ghp_", "0123456789abcdef0123456789abcdef0123");
    const submitMessage = (guardActive: boolean, payload: SecretIngressInput): boolean => {
      if (guardActive) {
        assertNoPlaintextSecrets(payload);
      }
      return true;
    };

    expect(() => submitMessage(true, { text: leaked })).toThrow(SecretIngressError);
    expect(submitMessage(false, { text: leaked })).toBe(true);
  });
});

describe("P1-A7 diff-walkthrough", () => {
  it("parses git diff --numstat including renames, binary files, quoted paths, and duplicate entries", () => {
    const numstat = [
      "12\t3\tapp/apps/server/src/security/secret-ingress-guard.ts",
      "-\t-\tassets/logo.png",
      "8\t2\tapp/apps/server/src/{old-dir => new-dir}/worker.ts",
      "4\t1\tlegacy.ts => modern.ts",
      '2\t0\t"docs/space name.md"',
      "3\t1\tapp/apps/server/src/security/secret-ingress-guard.ts",
    ].join("\n");

    const parsed = parseGitDiffNumstat(numstat);
    expect(parsed.map((e) => e.path)).toEqual([
      "app/apps/server/src/new-dir/worker.ts",
      "app/apps/server/src/security/secret-ingress-guard.ts",
      "assets/logo.png",
      "docs/space name.md",
      "modern.ts",
    ]);

    const merged = parsed.find(
      (e) => e.path === "app/apps/server/src/security/secret-ingress-guard.ts",
    );
    expect(merged?.added).toBe(15);
    expect(merged?.deleted).toBe(4);
    expect(merged?.totalLoc).toBe(19);

    const renamed = parsed.find((e) => e.path === "app/apps/server/src/new-dir/worker.ts");
    expect(renamed?.previousPath).toBe("app/apps/server/src/old-dir/worker.ts");

    const binary = parsed.find((e) => e.path === "assets/logo.png");
    expect(binary?.isBinary).toBe(true);
    expect(binary?.totalLoc).toBe(0);
  });

  it("rejects malformed numstat lines fail-fast", () => {
    expect(() => parseGitDiffNumstat("not-a-valid-numstat-line")).toThrow(ServiceError);
    expect(() => parseGitDiffNumstat("abc\t2\tsrc/a.ts")).toThrow(ServiceError);
    expect(() => parseGitDiffNumstat("-\t5\tsrc/a.ts")).toThrow(ServiceError);
  });

  it("extracts deterministic TS/Rust/Python import edges, ignores commented imports, and tags high-risk paths", () => {
    const slash = "/";
    const commentedImport = `${slash}${slash} import { fake } from "./ghost";`;
    const numstat = [
      "40\t10\tapp/apps/server/src/services/feature.ts",
      "25\t5\tapp/apps/server/src/security/token-check.ts",
      "10\t2\tcrates/af-cli/src/verify.rs",
      "5\t0\tcrates/af-cli/src/helper.rs",
      "12\t1\tscripts/check.py",
      "8\t0\tscripts/lib.py",
      "3\t1\t.agent-flow/ledger.jsonl",
      "6\t2\tapp/apps/server/drizzle/0001_init.sql",
      "4\t0\tpackage.json",
      "15\t0\tapp/apps/server/test/feature.test.ts",
    ].join("\n");

    const fileContents: Record<string, string> = {
      "app/apps/server/src/services/feature.ts": [
        commentedImport,
        'import { verifyToken } from "../security/token-check";',
        'import { z } from "zod";',
        'export { something } from "./shared-repo-util.js";',
      ].join("\n"),
      "app/apps/server/src/security/token-check.ts": 'import { createHash } from "node:crypto";',
      "crates/af-cli/src/verify.rs": "use crate::helper::run;\nmod helper;",
      "scripts/check.py": "from .lib import validate\nimport json",
    };

    const result = buildDiffWalkthrough({
      numstat,
      fileContents,
      knownRepoFiles: ["app/apps/server/src/services/shared-repo-util.ts"],
    });

    expect(result.schema).toBe("afdesk-diff-walkthrough/1");
    expect(result.summary.fileCount).toBe(10);
    expect(result.summary.totalLoc).toBe(149);
    expect(result.splitAdvisory.recommended).toBe(false);
    expect(result.splitAdvisory.reasons).toEqual([]);

    expect(result.edges).toContainEqual({
      from: "app/apps/server/src/services/feature.ts",
      to: "app/apps/server/src/security/token-check.ts",
      specifier: "../security/token-check",
      kind: "changed_internal",
    });
    expect(result.edges).toContainEqual({
      from: "app/apps/server/src/services/feature.ts",
      to: "app/apps/server/src/services/shared-repo-util.ts",
      specifier: "./shared-repo-util.js",
      kind: "repo_internal",
    });
    expect(result.edges).toContainEqual({
      from: "app/apps/server/src/services/feature.ts",
      to: "zod",
      specifier: "zod",
      kind: "external",
    });
    expect(result.edges.some((e) => e.specifier === "./ghost")).toBe(false);

    expect(result.edges).toContainEqual({
      from: "crates/af-cli/src/verify.rs",
      to: "crates/af-cli/src/helper.rs",
      specifier: "crate::helper",
      kind: "changed_internal",
    });
    expect(result.edges).toContainEqual({
      from: "scripts/check.py",
      to: "scripts/lib.py",
      specifier: ".lib",
      kind: "changed_internal",
    });

    expect(result.riskSummary.af_ledger_or_control).toBe(1);
    expect(result.riskSummary.security_boundary).toBe(1);
    expect(result.riskSummary.db_migration).toBe(1);
    expect(result.riskSummary.supply_chain_or_ci).toBe(1);
    expect(result.riskSummary.test_or_gate_surface).toBe(1);

    const tokenNode = result.nodes.find(
      (n) => n.path === "app/apps/server/src/security/token-check.ts",
    );
    expect(tokenNode?.inDegree).toBe(1);
    expect(tokenNode?.isHighRisk).toBe(true);
  });

  it("flags splitAdvisory when LOC > 1500 or files > 25 and preserves rename risk tags", () => {
    const largeLoc = buildDiffWalkthrough({
      numstat: `1200\t301\tapp/apps/server/src/security/auth.ts => app/apps/server/src/misc/plain.ts`,
    });
    expect(largeLoc.splitAdvisory.recommended).toBe(true);
    expect(largeLoc.splitAdvisory.reasons).toEqual(["loc_exceeded"]);
    expect(largeLoc.splitAdvisory.maxLocThreshold).toBe(DEFAULT_SPLIT_MAX_LOC);
    expect(largeLoc.nodes[0]?.riskCategories).toContain("security_boundary");

    const manyFilesLines: string[] = [];
    for (let i = 1; i <= DEFAULT_SPLIT_MAX_FILES + 1; i += 1) {
      manyFilesLines.push(`1\t0\tsrc/mod-${String(i).padStart(2, "0")}.ts`);
    }
    const manyFiles = buildDiffWalkthrough({ numstat: manyFilesLines.join("\n") });
    expect(manyFiles.splitAdvisory.recommended).toBe(true);
    expect(manyFiles.splitAdvisory.reasons).toEqual(["files_exceeded"]);
    expect(manyFiles.splitAdvisory.suggestedClusters.length).toBeGreaterThanOrEqual(1);

    const anomaly = classifyDiffPathRisk("../etc/passwd");
    expect(anomaly.isHighRisk).toBe(true);
    expect(anomaly.riskCategories).toContain("path_anomaly");
  });

  it("produces byte-identical graph output and digest regardless of numstat row order (idempotency)", () => {
    const lines = ["10\t2\tsrc/b.ts", "20\t4\tsrc/a.ts", "5\t1\tsrc/c.ts"];
    const contents = {
      "src/a.ts": 'import { b } from "./b";\nimport { c } from "./c";',
      "src/b.ts": 'import { c } from "./c";',
    };
    const forward = buildDiffWalkthrough({
      numstat: lines.join("\n"),
      fileContents: contents,
    });
    const reversed = buildDiffWalkthrough({
      numstat: [...lines].reverse().join("\n"),
      fileContents: contents,
    });

    expect(forward.graphDigest).toBe(reversed.graphDigest);
    expect(JSON.stringify(forward)).toBe(JSON.stringify(reversed));
  });

  it("disable-to-fail falsifier: raising thresholds above diff size suppresses splitAdvisory while defaults flag it", () => {
    const oversizedNumstat = "1600\t10\tsrc/huge.ts";
    const defaultResult = buildDiffWalkthrough({ numstat: oversizedNumstat });
    const relaxedResult = buildDiffWalkthrough({
      numstat: oversizedNumstat,
      maxLocThreshold: 10_000,
    });

    expect(defaultResult.splitAdvisory.recommended).toBe(true);
    expect(relaxedResult.splitAdvisory.recommended).toBe(false);
  });
});
