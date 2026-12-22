import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import {
  QaEvidenceListResponse,
  QaEvidenceRecord,
  QaEvidenceSubmitRequest,
} from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const samples = JSON.parse(
  readFileSync(
    join(
      import.meta.dirname,
      "../../../packages/contracts/test/fixtures/qa-evidence-strict-samples.json",
    ),
    "utf8",
  ),
) as {
  validSubmitSamples: Record<string, unknown>;
  invalidSubmitCases: { name: string; payload: unknown }[];
};

test("real server stores each valid QA evidence layer once and refuses malformed submissions", async ({
  request,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const url = `${server.url}/api/qa-evidence`;
    const list = async () => {
      const response = await request.get(url, { headers });
      expect(response.status()).toBe(200);
      return QaEvidenceListResponse.parse(await response.json());
    };

    for (const { name, payload } of samples.invalidSubmitCases) {
      const refused = await request.post(url, { headers, data: payload });
      expect(refused.status(), name).toBe(400);
    }
    expect((await list()).records).toEqual([]);

    const created: QaEvidenceRecord[] = [];
    for (const [layer, raw] of Object.entries(samples.validSubmitSamples)) {
      const sample = QaEvidenceSubmitRequest.parse(raw);
      const artifacts = sample.artifacts.map((artifact) => {
        const bytes = Buffer.from(`evidence for ${artifact.artifactId}`);
        const file = join(server.home, "qa-evidence", artifact.relativePath);
        mkdirSync(dirname(file), { recursive: true });
        writeFileSync(file, bytes);
        return {
          ...artifact,
          sha256: createHash("sha256").update(bytes).digest("hex"),
          sizeBytes: bytes.length,
        };
      });
      const response = await request.post(url, { headers, data: { ...sample, artifacts } });
      expect(response.status(), layer).toBe(201);
      const record = QaEvidenceRecord.parse(await response.json());
      expect(record.verdict.status, layer).toBe("observed_valid");
      created.push(record);
    }

    const listed = await list();
    expect(new Set(listed.records.map((record) => record.evidenceId))).toEqual(
      new Set(created.map((record) => record.evidenceId)),
    );
    expect(Object.values(listed.countsByLayer)).toEqual([1, 1, 1, 1, 1]);
    for (const record of created) {
      const detail = await request.get(`${url}/${record.evidenceId}`, { headers });
      expect(QaEvidenceRecord.parse(await detail.json())).toEqual(record);
    }
  } finally {
    await server.stop();
  }
});
