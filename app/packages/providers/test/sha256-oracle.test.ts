import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

const FIPS_VECTORS: ReadonlyArray<{ label: string; bytes: Buffer; expected: string }> = [
  {
    label: "empty",
    bytes: Buffer.alloc(0),
    expected: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  },
  {
    label: "abc",
    bytes: Buffer.from("abc", "utf8"),
    expected: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
  },
  {
    label: "448_bit_two_block",
    bytes: Buffer.from("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq", "utf8"),
    expected: "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
  },
  {
    label: "896_bit_long",
    bytes: Buffer.from(
      "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
      "utf8",
    ),
    expected: "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
  },
  {
    label: "padding_boundary_55",
    bytes: Buffer.alloc(55, 0x61),
    expected: "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
  },
  {
    label: "padding_boundary_56",
    bytes: Buffer.alloc(56, 0x61),
    expected: "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
  },
  {
    label: "padding_boundary_64",
    bytes: Buffer.alloc(64, 0x61),
    expected: "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
  },
  {
    label: "one_million_a",
    bytes: Buffer.alloc(1_000_000, 0x61),
    expected: "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
  },
];

const RELEASE_BINARY = resolve(import.meta.dirname, "../../../../target/release/af-provider-exec");

describe("SHA-256 3-way external oracle (FIPS 180-4 / shasum -a 256 / node:crypto / Rust)", () => {
  const dirs: string[] = [];

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("matches FIPS 180-4 vectors across node:crypto, shasum -a 256, and af-provider-exec", () => {
    const dir = mkdtempSync(join(tmpdir(), "af-sha256-oracle-"));
    dirs.push(dir);
    expect(existsSync(RELEASE_BINARY)).toBe(true);

    for (const vec of FIPS_VECTORS) {
      const filePath = join(dir, `${vec.label}.bin`);
      writeFileSync(filePath, vec.bytes);

      const nodeHex = createHash("sha256").update(vec.bytes).digest("hex");
      expect(nodeHex, `${vec.label} node:crypto`).toBe(vec.expected);

      const shasumOut = execFileSync("shasum", ["-a", "256", filePath], {
        encoding: "utf8",
      });
      const shasumHex = shasumOut.trim().split(/\s+/)[0];
      expect(shasumHex, `${vec.label} shasum`).toBe(vec.expected);

      const rustOut = execFileSync(RELEASE_BINARY, ["sha256", "--file", filePath], {
        encoding: "utf8",
      }).trim();
      expect(rustOut, `${vec.label} af-provider-exec`).toBe(vec.expected);
    }
  });
});
