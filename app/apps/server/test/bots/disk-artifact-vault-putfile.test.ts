import { createHash } from "node:crypto";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  truncateSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { createDiskArtifactVault } from "../../src/bots/p45-wiring/adapters";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("DiskArtifactVault putFile", () => {
  it("streams and atomically commits temp file into content-addressed vault path", async () => {
    const homeDir = makeTempDir("af-vault-home-");
    const stageDir = makeTempDir("af-vault-stage-");
    const vault = createDiskArtifactVault(homeDir);

    const payload = Buffer.alloc(256 * 1024);
    for (let i = 0; i < payload.length; i += 1) {
      payload[i] = i & 0xff;
    }
    const expectedSha = createHash("sha256").update(payload).digest("hex");
    const tmpPath = join(stageDir, "media-output.mp4");
    writeFileSync(tmpPath, payload);

    const result = await vault.putFile(tmpPath, expectedSha);
    expect(result.vaultRef).toBe(`sha256:${expectedSha}`);
    expect(result.sha256).toBe(expectedSha);
    expect(result.bytes).toBe(payload.length);
    expect(result.path).toBe(join(homeDir, "deliverables", "sha256", expectedSha));
    expect(existsSync(result.path)).toBe(true);
    expect(existsSync(tmpPath)).toBe(false);

    const fetched = vault.get(result.vaultRef);
    expect(fetched).not.toBeNull();
    expect(fetched?.sha256).toBe(expectedSha);
    expect(fetched?.bytes).toEqual(payload);

    const duplicateTmpPath = join(stageDir, "media-output-dup.mp4");
    writeFileSync(duplicateTmpPath, payload);
    const dedupResult = await vault.putFile(duplicateTmpPath, expectedSha);
    expect(dedupResult).toEqual(result);
    expect(existsSync(duplicateTmpPath)).toBe(false);
    expect(readFileSync(result.path)).toEqual(payload);
  });

  it("rejects sha256 mismatch without committing anything to the vault", async () => {
    const homeDir = makeTempDir("af-vault-home-");
    const stageDir = makeTempDir("af-vault-stage-");
    const vault = createDiskArtifactVault(homeDir);

    const payload = Buffer.from("actual-streamed-media-content");
    const actualSha = createHash("sha256").update(payload).digest("hex");
    const wrongSha = "0".repeat(64);
    const tmpPath = join(stageDir, "mismatched.bin");
    writeFileSync(tmpPath, payload);

    await expect(vault.putFile(tmpPath, wrongSha)).rejects.toThrow(/sha256 mismatch/i);

    const vaultDir = join(homeDir, "deliverables", "sha256");
    expect(readdirSync(vaultDir)).toEqual([]);
    expect(vault.get(`sha256:${actualSha}`)).toBeNull();
    expect(vault.get(`sha256:${wrongSha}`)).toBeNull();
  });

  it("rejects invalid expectedSha256 format and symlink inputs while preserving put/get behavior", async () => {
    const homeDir = makeTempDir("af-vault-home-");
    const stageDir = makeTempDir("af-vault-stage-");
    const vault = createDiskArtifactVault(homeDir);

    const realFile = join(stageDir, "real.bin");
    const linkFile = join(stageDir, "link.bin");
    writeFileSync(realFile, "hello-vault");
    symlinkSync(realFile, linkFile);

    await expect(vault.putFile(realFile, "not-a-sha256")).rejects.toThrow(/expectedSha256/i);
    await expect(vault.putFile(linkFile)).rejects.toThrow(/non-symlink/i);

    const stored = vault.put("legacy-put-content");
    expect(vault.get(stored.vaultRef)?.sha256).toBe(stored.sha256);
    expect(vault.get(stored.vaultRef)?.bytes.toString("utf8")).toBe("legacy-put-content");

    writeFileSync(join(homeDir, "deliverables", "sha256", stored.sha256), "tampered");
    expect(vault.get(stored.vaultRef)).toBeNull();
  });

  it("detects corrupted existing target file and atomically replaces it during putFile, and verifies streaming via verifyFile", async () => {
    const homeDir = makeTempDir("af-vault-home-");
    const stageDir = makeTempDir("af-vault-stage-");
    const vault = createDiskArtifactVault(homeDir);

    const payload = Buffer.concat([
      Buffer.from([0x00, 0x00, 0x00, 0x18]),
      Buffer.from("ftypisom0000", "ascii"),
      Buffer.alloc(128 * 1024, 0x5a),
    ]);
    const expectedSha = createHash("sha256").update(payload).digest("hex");
    const targetPath = join(homeDir, "deliverables", "sha256", expectedSha);

    // Pre-seed corrupted file at the exact destination sha256 path
    writeFileSync(targetPath, Buffer.from("corrupted-bytes-on-disk"));
    expect(await vault.verifyFile(`sha256:${expectedSha}`)).toBeNull();

    const tmpPath = join(stageDir, "fresh-video.mp4");
    writeFileSync(tmpPath, payload);

    const result = await vault.putFile(tmpPath, expectedSha);
    expect(result.sha256).toBe(expectedSha);
    expect(result.bytes).toBe(payload.length);
    expect(existsSync(tmpPath)).toBe(false);
    expect(readFileSync(targetPath)).toEqual(payload);

    const verified = await vault.verifyFile(`sha256:${expectedSha}`);
    expect(verified).not.toBeNull();
    expect(verified?.sha256).toBe(expectedSha);
    expect(verified?.bytes).toBe(payload.length);
    expect(verified?.headerBytes.subarray(4, 8).toString("ascii")).toBe("ftyp");
    expect(verified?.headerBytes.length).toBe(64);
  });

  it("throws artifact_too_large_for_memory_read on sync get() for files >32 MiB while verifyFile() and readHeaderBytes() succeed", async () => {
    const homeDir = makeTempDir("af-vault-home-");
    const stageDir = makeTempDir("af-vault-stage-");
    const vault = createDiskArtifactVault(homeDir);

    const oversizedBytes = 33 * 1024 * 1024;
    const tmpPath = join(stageDir, "oversized-media.mp4");
    writeFileSync(tmpPath, Buffer.from("\x00\x00\x00\x18ftypisom0000", "latin1"));
    truncateSync(tmpPath, oversizedBytes);

    const stored = await vault.putFile(tmpPath);
    expect(stored.bytes).toBe(oversizedBytes);
    expect(() => vault.get(stored.vaultRef)).toThrow(/artifact_too_large_for_memory_read/);

    const verified = await vault.verifyFile(stored.vaultRef);
    expect(verified).not.toBeNull();
    expect(verified?.sha256).toBe(stored.sha256);
    expect(verified?.bytes).toBe(oversizedBytes);
    expect(verified?.headerBytes.subarray(4, 8).toString("ascii")).toBe("ftyp");
    expect(verified?.headerBytes.length).toBe(64);

    const headerOnly = vault.readHeaderBytes(stored.vaultRef);
    expect(headerOnly).not.toBeNull();
    expect(headerOnly?.sha256).toBe(stored.sha256);
    expect(headerOnly?.bytes).toBe(oversizedBytes);
    expect(headerOnly?.headerBytes.length).toBe(64);
  });
});
