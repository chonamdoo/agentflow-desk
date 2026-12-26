import { waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi, httpSessionConflictApi } from "@/lib/api/http-orchestration";
import { foldDigest } from "@/lib/orchestration";

const digest = [
  '<codeden_status scope="all projects" at="2026-11-07T10:00:00.000Z">',
  "## demo (p1)",
  "Running: none",
  "</codeden_status>",
].join("\n");
/** A PM message notice quoting several paragraphs, as the server renders it. */
const pmUpdates = [
  "Updates since your last turn:",
  '- (pm.message) [demo] Update from the PM of demo · "The picker session asked the user a question in the inbox.',
  "",
  "My recommendation: say yes if the user wants it. It's small and fits the same PR.",
  "",
  "I've told the session to carry on meanwhile, so the question isn't blocking it.\"",
].join("\n");
const userText =
  "In demo, the sidebar cuts off details when it is narrow.\n\nAlso, how does archiving work?";
const tagged = (list: string) => `<codeden_updates>\n${list}\n</codeden_updates>`;

describe("foldDigest", () => {
  it("ends a delimited updates block at its closing tag, whatever the notices contain", () => {
    const folded = foldDigest(`${digest}\n\n${tagged(pmUpdates)}\n\n${userText}`);
    expect(folded.updates).toBe(pmUpdates);
    expect(folded.text).toBe(userText);
    // Quotes and blank lines in the sender's own text do not matter either.
    const quoted = 'Reply "yes"\n\nThen "carry on';
    expect(foldDigest(`${digest}\n\n${tagged(pmUpdates)}\n\n${quoted}`).text).toBe(quoted);
  });
});

describe("http orchestration api", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("calls the orchestration, conflict and session routes", async () => {
    const calls: { url: string; method: string; body: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        calls.push({
          url,
          method: init.method ?? "GET",
          body: init.body && JSON.parse(String(init.body)),
        });
        const json = url.endsWith("/messages")
          ? { sessionId: "s-orch", status: "sent" }
          : url.includes("/conflicts?")
            ? []
            : {};
        return new Response(JSON.stringify(json), { status: 200 });
      }),
    );
    const http = createFetcher("http://127.0.0.1:1", () => {});
    const orchestration = httpOrchestrationApi(http);
    await orchestration.send("orchestrator", null, { text: "hi" });
    await orchestration.send("pm", "p1", { text: "hey" }, "steer");
    await httpSessionConflictApi(http).listConflicts({ projectId: "p1" });
    await waitFor(() => expect(calls).toHaveLength(3));
    expect(calls.map((c) => [c.method, c.url])).toEqual([
      ["POST", "http://127.0.0.1:1/api/orchestration/orchestrator/messages"],
      ["POST", "http://127.0.0.1:1/api/orchestration/projects/p1/pm/messages"],
      ["GET", "http://127.0.0.1:1/api/conflicts?projectId=p1"],
    ]);
    expect(calls[1]?.body).toEqual({
      input: { text: "hey" },
      whenBusy: "steer",
      clientMessageId: expect.any(String),
    });
  });
});
