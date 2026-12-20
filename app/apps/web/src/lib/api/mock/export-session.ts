import {
  redactAndCount,
  type SessionSnapshot,
  type SessionTranscriptExport,
} from "@codeden/contracts";

/**
 * The mock's "export as Markdown": the title and the root thread's messages, secrets redacted.
 * The real export is written by the server (`GET /api/sessions/:id/export`), with tool calls,
 * subagents and cost.
 */
export function mockExportSession(snap: SessionSnapshot): SessionTranscriptExport {
  const { session } = snap;
  const title = session.title ?? session.purpose;
  const blocks = [`# ${title}`, "_Exported from the AgentFlow mock._", "---"];
  for (const { threadId, item } of snap.items) {
    if (threadId !== session.rootThreadId) continue;
    if (item.kind === "user_message") blocks.push(`**User**\n\n${item.input.text.trim()}`);
    if (item.kind === "assistant_message" && item.text.trim()) {
      blocks.push(`**Agent**\n\n${item.text.trim()}`);
    }
  }
  const slug =
    title
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60)
      .replace(/-+$/, "") || "session";
  const date = new Date().toISOString().slice(0, 10);
  const markdown = redactAndCount(`${blocks.join("\n\n")}\n`).text;
  const turns = snap.turns.map((turn) => ({
    id: turn.id,
    threadId: turn.threadId,
    status: turn.status,
    startedAt: turn.startedAt,
    completedAt: turn.completedAt,
    items: snap.items
      .filter((entry) => entry.turnId === turn.id && entry.item.kind !== "reasoning")
      .map((entry) => {
        const sanitized =
          entry.item.kind === "subagent"
            ? (({ controllable: _controllable, controlId: _controlId, ...rest }) => rest)(
                entry.item,
              )
            : entry.item;
        return {
          threadId: entry.threadId,
          turnId: entry.turnId,
          kind: entry.item.kind,
          item: JSON.parse(redactAndCount(JSON.stringify(sanitized)).text) as unknown,
        };
      }),
  }));
  return {
    fileName: `${slug}-${date}.md`,
    markdown,
    jsonFileName: `${slug}-${date}.json`,
    json: {
      schemaVersion: 1,
      exportedAt: new Date().toISOString(),
      session: {
        id: session.id,
        title: session.title,
        purpose: session.purpose,
        role: session.role,
        provider: session.provider,
        model: session.model,
        projectId: session.projectId,
        branch: session.branch,
        status: session.status,
        rootThreadId: session.rootThreadId,
      },
      turns,
    },
  };
}
