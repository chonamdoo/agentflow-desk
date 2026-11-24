import { describe, expect, it } from "vitest";
import {
  assertNoPlaintextSecrets,
  MAX_REPORTED_MATCHES,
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

function makeToken(prefix: string, body: string): string {
  return `${prefix}${body}`;
}

describe("P0-A2 secret-ingress-guard", () => {
  it("detects every required credential pattern including PGP, AWS secret, long Bearer, and alg:none JWT without echoing secrets", () => {
    const ghp = makeToken("ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789");
    const finePat = makeToken("github_pat_", "11AAABBBCCC_0123456789abcdefGHIJKL");
    const skKey = makeToken("sk-proj-", "9876543210abcdefghijklmnopQRSTUV");
    const xaiKey = makeToken("xai-", "zyxwvutsrqponmlkjihgfedcba01234567");
    const awsKey = makeToken("AKIA", "IOSFODNN7EXAMPLE");
    const awsSecret = makeToken(
      "AWS_SECRET_ACCESS_KEY=",
      "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    );
    const awsSecretJson = `"aws_secret_access_key":"wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"`;
    const awsCliSecret = `"SecretAccessKey": "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"`;
    const pemKey =
      "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtest1234\n-----END RSA PRIVATE KEY-----";
    const pgpKey =
      "-----BEGIN PGP PRIVATE KEY BLOCK-----\nlQOYBGTestSecretBody123456\n-----END PGP PRIVATE KEY BLOCK-----";
    const longBearer = makeToken("Bearer ", "a".repeat(2_200));
    const jwtSigned = [
      "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
      "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
      "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
    ].join(".");
    const jwtUnsigned = "eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjM0NTY3ODkwIn0.";

    const cases = [
      { name: "ghp", secret: ghp, kind: "github_pat_classic" },
      { name: "github_pat", secret: finePat, kind: "github_pat_fine_grained" },
      { name: "sk", secret: skKey, kind: "api_secret_key" },
      { name: "xai", secret: xaiKey, kind: "xai_api_key" },
      { name: "aws_id", secret: awsKey, kind: "aws_access_key_id" },
      { name: "aws_secret", secret: awsSecret, kind: "aws_secret_access_key" },
      { name: "aws_secret_json", secret: awsSecretJson, kind: "aws_secret_access_key" },
      { name: "aws_cli_secret", secret: awsCliSecret, kind: "aws_secret_access_key" },
      { name: "pem", secret: pemKey, kind: "pem_private_key" },
      { name: "pgp", secret: pgpKey, kind: "pem_private_key" },
      { name: "long_bearer", secret: longBearer, kind: "bearer_token" },
      { name: "jwt_signed", secret: jwtSigned, kind: "jwt_token" },
      { name: "jwt_unsigned", secret: jwtUnsigned, kind: "jwt_token" },
    ] as const;

    for (const tc of cases) {
      const payload = `deploy using ${tc.secret} immediately`;
      const result = scanIngressForSecrets({ text: payload });
      expect(result.allowed, tc.name).toBe(false);
      expect(result.rejectionReason).toBe(SECRET_INGRESS_REJECTION_REASON);
      expect(result.matches[0]?.kind).toBe(tc.kind);
      expect(result.matches[0]?.redacted).toBe(`[redacted:${tc.kind}]`);
      expect(result.redactedText).not.toContain(tc.secret);
      expect(JSON.stringify(result)).not.toContain(tc.secret);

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
      expect(JSON.stringify(secErr.toJSON())).not.toContain(tc.secret);
    }
  });

  it("merges overlapping known secrets and redacts truncated PEM bodies completely", () => {
    const s1 = "aaaa1111";
    const s2 = "1111bbbbbbbbbbbbbbbb";
    const overlap = scanIngressForSecrets(
      { text: `val=aaaa1111bbbbbbbbbbbbbbbb` },
      { knownSecrets: [s1, s2] },
    );
    expect(overlap.allowed).toBe(false);
    expect(overlap.matches).toHaveLength(2);
    expect(overlap.redactedText).toBe("val=[redacted:known_vault_secret]");
    expect(overlap.redactedText).not.toContain("bbbb");

    const truncatedPem =
      "-----BEGIN PRIVATE KEY----- \t\nMIIEpSECRETBODYxyz1234567890\nSECONDLINE9876543210ABCDEF\nZw==\n\nregular note";
    const pemRes = scanIngressForSecrets({ text: truncatedPem });
    expect(pemRes.allowed).toBe(false);
    expect(pemRes.redactedText).not.toContain("MIIEpSECRETBODY");
    expect(pemRes.redactedText).not.toContain("SECONDLINE");
    expect(pemRes.redactedText).not.toContain("Zw==");
    expect(pemRes.redactedText).toContain("regular note");

    const truncatedPgp =
      "-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: GnuPG v2\n\nlQOYBGTruncatedSecretBody1234567890\n=ABCD\n\nsafe tail";
    const pgpRes = scanIngressForSecrets({ text: truncatedPgp });
    expect(pgpRes.allowed).toBe(false);
    expect(pgpRes.redactedText).not.toContain("lQOYBGTruncatedSecretBody");
    expect(pgpRes.redactedText).toContain("safe tail");

    const longInlineChunk = `${"A".repeat(5_200)}MARKER==`;
    const singleLinePem = `-----BEGIN PRIVATE KEY----- ${longInlineChunk} ABCD12345678901234== safe`;
    const singleLineRes = scanIngressForSecrets({ text: singleLinePem });
    expect(singleLineRes.allowed).toBe(false);
    expect(singleLineRes.redactedText).not.toContain("MARKER");
    expect(singleLineRes.redactedText).toContain("safe");

    const punctuatedInlineCases = [
      { raw: "-----BEGIN PRIVATE KEY----- MIIEpINLINEBODY1234567890.", tail: "." },
      { raw: '"-----BEGIN PRIVATE KEY----- MIIEpINLINEBODY1234567890"', tail: '"' },
      { raw: "(-----BEGIN PRIVATE KEY----- MIIEpINLINEBODY1234567890)", tail: ")" },
      { raw: "-----BEGIN PRIVATE KEY----- MIIEpINLINEBODY1234567890, ok", tail: ", ok" },
      { raw: "-----BEGIN PRIVATE KEY-----MIIEpINLINEBODY1234567890 safe", tail: " safe" },
    ];
    for (const c of punctuatedInlineCases) {
      const r = scanIngressForSecrets({ text: c.raw });
      expect(r.allowed).toBe(false);
      expect(r.redactedText).not.toContain("MIIEpINLINEBODY");
      expect(r.redactedText).toContain(c.tail);
    }
  });

  it("catches UTF-16LE attachments, invisible Unicode variation/tag/filler obfuscation, and attachment-name secrets without leaking them", () => {
    const knownSecret = "vault-prod-pass-948271";
    const ghp = makeToken("ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789");
    const utf16Buf = Buffer.from(`\uFEFFtoken=${ghp}`, "utf16le");
    const obfuscatedVariants = [
      `${ghp.slice(0, 6)}\u200b${ghp.slice(6)}`,
      `${ghp.slice(0, 8)}\uFE0F${ghp.slice(8)}`,
      `${ghp.slice(0, 8)}\u{E0041}${ghp.slice(8)}`,
      `${ghp.slice(0, 8)}\u3164${ghp.slice(8)}`,
      `${ghp.slice(0, 8)}\u034F${ghp.slice(8)}`,
      `${ghp.slice(0, 8)}\u2800${ghp.slice(8)}`,
    ];

    for (const variant of obfuscatedVariants) {
      const obfRes = scanIngressForSecrets({ text: `obfuscated ${variant}` });
      expect(obfRes.allowed).toBe(false);
      expect(obfRes.redactedText).toBe("obfuscated [redacted:github_pat_classic]");
    }

    const res = scanIngressForSecrets(
      {
        text: `obfuscated ${obfuscatedVariants[0]}`,
        attachments: [
          { name: `notes-${knownSecret}.txt`, content: "ok" },
          { name: "win.txt", content: new Uint8Array(utf16Buf) },
        ],
      },
      { knownSecrets: [knownSecret] },
    );

    expect(res.allowed).toBe(false);
    expect(res.matches.map((m) => m.source)).toEqual([
      "text",
      "attachment_name",
      "attachment_content",
    ]);
    expect(res.redactedText).toBe("obfuscated [redacted:github_pat_classic]");
    expect(res.matches[1]?.attachmentName).toBe("notes-[redacted:known_vault_secret].txt");
    expect(JSON.stringify(res)).not.toContain(knownSecret);
    expect(JSON.stringify(res)).not.toContain(ghp);
  });

  it("caps reported matches while redacting every occurrence on repeated PEM headers", () => {
    const payload = "-----BEGIN PRIVATE KEY-----".repeat(50_000);
    const res = scanIngressForSecrets({ text: payload });
    expect(res.allowed).toBe(false);
    expect(res.totalMatches).toBe(50_000);
    expect(res.matches.length).toBe(MAX_REPORTED_MATCHES);
    expect(res.redactedText).not.toContain("BEGIN PRIVATE KEY");
  });

  it("allows benign prose and documentation placeholders", () => {
    const benignInputs: readonly SecretIngressInput[] = [
      { text: "Please run Bearer auth flow with Bearer <token>." },
      { text: "Branch task-sk-very-long-hyphenated-branch-name-1234567890 is ready." },
      { text: "Prefix AKIA is documented in Vault setup docs." },
      { text: "Discuss github_pat_short and sk-dev-local flags." },
      { text: "Clean", attachments: [{ name: "report.md", content: "All metrics green." }] },
    ];
    for (const input of benignInputs) {
      const res = scanIngressForSecrets(input, { knownSecrets: ["actual-vault-secret-999"] });
      expect(res.allowed).toBe(true);
      expect(res.rejectionReason).toBeNull();
      expect(res.matches).toHaveLength(0);
    }
  });

  it("fails closed with exact HTTP statuses and codes on oversized inputs and invalid options", () => {
    const expectServiceErr = (fn: () => unknown, status: number, code: string) => {
      let caught: unknown;
      try {
        fn();
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ServiceError);
      expect((caught as ServiceError).status).toBe(status);
      expect((caught as ServiceError).code).toBe(code);
    };

    expectServiceErr(
      () => scanIngressForSecrets({ text: "x".repeat(128) }, { maxTotalScanBytes: 64 }),
      413,
      "ingress_payload_too_large",
    );
    expectServiceErr(
      () =>
        scanIngressForSecrets(
          {
            attachments: [
              { name: "a.txt", content: "1" },
              { name: "b.txt", content: "2" },
            ],
          },
          { maxAttachments: 1 },
        ),
      413,
      "ingress_too_many_attachments",
    );
    expectServiceErr(
      () => scanIngressForSecrets({ text: "ok" }, { minKnownSecretLength: 2 }),
      400,
      "invalid_guard_option",
    );
    expectServiceErr(
      () => scanIngressForSecrets({ text: "ok" }, { knownSecrets: ["ab"] }),
      400,
      "invalid_guard_option",
    );
  });

  it("is strictly idempotent across repeated scans", () => {
    const secret = makeToken("xai-", "11223344556677889900aabbccddeeff");
    const first = scanIngressForSecrets({ text: `key=${secret}` });
    const second = scanIngressForSecrets({ text: `key=${secret}` });
    expect(JSON.stringify(first)).toBe(JSON.stringify(second));
  });
});

describe("P1-A7 diff-walkthrough", () => {
  it("parses numstat including both-quoted renames, brace renames, binary files, and duplicates", () => {
    const numstat = [
      "12\t3\tapp/apps/server/src/security/secret-ingress-guard.ts",
      "-\t-\tassets/logo.png",
      "8\t2\tapp/apps/server/src/{old-dir => new-dir}/worker.ts",
      '4\t1\t"a\\tb.ts" => "c d\\303\\251.ts"',
      '1\t0\t"x\\ay\\vz.ts"',
      "3\t1\tapp/apps/server/src/security/secret-ingress-guard.ts",
    ].join("\n");

    const parsed = parseGitDiffNumstat(numstat);
    const quotedRename = parsed.find((e) => e.path === "c d\u00e9.ts");
    expect(quotedRename?.previousPath).toBe("a\tb.ts");
    expect(parsed.some((e) => e.path === "x\x07y\x0bz.ts")).toBe(true);

    const merged = parsed.find(
      (e) => e.path === "app/apps/server/src/security/secret-ingress-guard.ts",
    );
    expect(merged?.added).toBe(15);
    expect(merged?.deleted).toBe(4);

    const binary = parsed.find((e) => e.path === "assets/logo.png");
    expect(binary?.isBinary).toBe(true);
  });

  it("rejects malformed numstat lines fail-fast with exact error code", () => {
    for (const bad of ["not-valid", "abc\t2\tsrc/a.ts", "-\t5\tsrc/a.ts"]) {
      let caught: unknown;
      try {
        parseGitDiffNumstat(bad);
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ServiceError);
      expect((caught as ServiceError).status).toBe(400);
      expect((caught as ServiceError).code).toBe("invalid_numstat_line");
    }
  });

  it("extracts accurate TS/Rust/Python edges without string-literal or comment false edges and deduplicates degrees", () => {
    const slash = "/";
    const commentedImport = `${slash}${slash} import { fake } from "./ghost";`;
    const numstat = [
      "40\t10\tapp/apps/server/src/services/feature.ts",
      "25\t5\tapp/apps/server/src/security/token-check.ts",
      "10\t2\tcrates/af-cli/src/lib.rs",
      "5\t0\tcrates/af-cli/src/a.rs",
      "5\t0\tcrates/af-cli/src/b.rs",
      "12\t1\tscripts/check.py",
      "8\t0\tscripts/lib.py",
    ].join("\n");

    const fileContents: Record<string, string> = {
      "app/apps/server/src/services/feature.ts": [
        commentedImport,
        "const fixture = \"import { notReal } from './not-real'\";",
        'import { verifyToken } from "../security/token-check";',
        'import { z } from "zod";',
        'export { util } from "./shared-repo-util.js";',
      ].join("\n"),
      "crates/af-cli/src/lib.rs": [
        "use crate::{a::{x, y, z}, b as beta};",
        "use serde::Serialize;",
        "mod a;",
      ].join("\n"),
      "crates/af-cli/src/a.rs": "use crate::x::unterminated\n".repeat(4_000),
      "scripts/check.py": "from .lib import validate\r\nimport os, sys # stdlib\r\n",
    };

    const result = buildDiffWalkthrough({
      numstat,
      fileContents,
      knownRepoFiles: ["app/apps/server/src/services/shared-repo-util.ts"],
    });

    expect(result.edges.some((e) => e.specifier === "./ghost")).toBe(false);
    expect(result.edges.some((e) => e.specifier === "./not-real")).toBe(false);
    expect(result.edges.some((e) => e.specifier === "crate::y")).toBe(false);
    expect(result.edges).toContainEqual({
      from: "crates/af-cli/src/lib.rs",
      to: "crates/af-cli/src/a.rs",
      specifier: "crate::a",
      kind: "changed_internal",
    });
    expect(result.edges).toContainEqual({
      from: "crates/af-cli/src/lib.rs",
      to: "crates/af-cli/src/b.rs",
      specifier: "crate::b",
      kind: "changed_internal",
    });
    expect(result.edges).toContainEqual({
      from: "crates/af-cli/src/lib.rs",
      to: "serde",
      specifier: "serde",
      kind: "external",
    });
    expect(result.edges).toContainEqual({
      from: "scripts/check.py",
      to: "os",
      specifier: "os",
      kind: "external",
    });
    expect(result.edges).toContainEqual({
      from: "scripts/check.py",
      to: "sys",
      specifier: "sys",
      kind: "external",
    });

    const rustANode = result.nodes.find((n) => n.path === "crates/af-cli/src/a.rs");
    expect(rustANode?.inDegree).toBe(1);
  });

  it("classifies real schema/supply-chain/bidi-anomaly paths accurately without substring false positives", () => {
    expect(classifyDiffPathRisk("app/apps/server/src/db/schema-core.ts").riskCategories).toContain(
      "db_migration",
    );
    expect(classifyDiffPathRisk("crates/af-install/build.rs").riskCategories).toContain(
      "supply_chain_or_ci",
    );
    expect(classifyDiffPathRisk(".gitmodules").riskCategories).toContain("supply_chain_or_ci");
    expect(classifyDiffPathRisk("AGENTS.md").riskCategories).toContain("supply_chain_or_ci");
    expect(classifyDiffPathRisk("src/a\u202Ecod.ts").riskCategories).toContain("path_anomaly");
    expect(classifyDiffPathRisk("src/a\u061Ccod.ts").riskCategories).toContain("path_anomaly");

    expect(
      classifyDiffPathRisk("app/apps/web/src/components/keyboard-help.tsx").riskCategories,
    ).toEqual([]);
    expect(classifyDiffPathRisk("docs/authors.md").riskCategories).toEqual([]);
  });

  it("flags splitAdvisory over thresholds and produces byte-identical idempotent output", () => {
    const big = buildDiffWalkthrough({
      numstat:
        "1200\t301\tapp/apps/server/src/security/auth.ts => app/apps/server/src/misc/plain.ts",
    });
    expect(big.splitAdvisory.recommended).toBe(true);
    expect(big.splitAdvisory.reasons).toEqual(["loc_exceeded"]);
    expect(big.splitAdvisory.maxLocThreshold).toBe(DEFAULT_SPLIT_MAX_LOC);
    expect(big.nodes[0]?.riskCategories).toContain("security_boundary");

    const manyLines = Array.from(
      { length: DEFAULT_SPLIT_MAX_FILES + 1 },
      (_, idx) => `1\t0\tsrc/mod-${String(idx + 1).padStart(2, "0")}.ts`,
    );
    const many = buildDiffWalkthrough({ numstat: manyLines.join("\n") });
    expect(many.splitAdvisory.recommended).toBe(true);
    expect(many.splitAdvisory.reasons).toEqual(["files_exceeded"]);

    const lines = ["10\t2\tsrc/b.ts", "20\t4\tsrc/a.ts", "5\t1\tsrc/c.ts"];
    const contents = {
      "src/a.ts": 'import { b } from "./b";',
      "src/b.ts": 'import { c } from "./c";',
    };
    const fwd = buildDiffWalkthrough({ numstat: lines.join("\n"), fileContents: contents });
    const rev = buildDiffWalkthrough({
      numstat: [...lines].reverse().join("\n"),
      fileContents: contents,
    });
    expect(fwd.graphDigest).toBe(rev.graphDigest);
    expect(JSON.stringify(fwd)).toBe(JSON.stringify(rev));

    const massiveImports = buildDiffWalkthrough({
      numstat: "200000\t0\tcrates/big/src/lib.rs\n200000\t0\tscripts/big.py",
      fileContents: {
        "crates/big/src/lib.rs": "use serde::Serialize;\n".repeat(200_000),
        "scripts/big.py": "import json\n".repeat(200_000),
      },
    });
    expect(massiveImports.edges).toEqual([
      { from: "crates/big/src/lib.rs", to: "serde", specifier: "serde", kind: "external" },
      { from: "scripts/big.py", to: "json", specifier: "json", kind: "external" },
    ]);
  });
});
