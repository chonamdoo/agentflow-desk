import type { Item } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { activityOf } from "@/components/factory-view/scene/activity";
import { redactSecrets } from "@/lib/redact";

/**
 * Issue #264 (the user's addition): thought bubbles show what each agent is doing right now,
 * from its live transcript, using only titles, redacted, one per agent and at most one change
 * every two seconds.
 */

const base = { id: "i1", status: "in_progress" as const };
const tool = (patch: Record<string, unknown>) =>
  ({ ...base, kind: "tool_call", toolName: "Tool", ...patch }) as Item;

describe("bubble text (#264)", () => {
  it("never shows a secret", () => {
    const leaks = [
      activityOf(tool({ toolKind: "search", query: "token=ghp_0123456789abcdefghij0123456789" })),
      activityOf({
        ...base,
        kind: "reasoning",
        text: "Use sk-ant-api03-abcdefghijklmnop0123 here",
      }),
      activityOf(tool({ toolKind: "web", title: "GET https://bot:hunter2@example.com" })),
      // A password glued into a variable's name (#315 review): the bubble used to show it.
      activityOf({
        ...base,
        kind: "assistant_message",
        text: "Run it with PGPASSWORD=hunter2-correct psql",
      }),
      activityOf({ ...base, kind: "reasoning", text: "MYSQL_PWD=hunter22 mysql -u app" }),
    ].map((a) => a?.text ?? "");
    for (const t of leaks) {
      expect(t).not.toMatch(/ghp_|sk-ant|hunter2/);
      expect(t).toContain("***");
    }
  });
});

describe("secret redaction (#264)", () => {
  it("masks credentials, tokens, key=value secrets, JWTs and long opaque strings", () => {
    const jwt =
      "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
    expect(
      [
        "https://user:pa55word@github.com/acme/shop.git",
        "Authorization: Bearer abcdefghijklmnop",
        "API_KEY=abc123 password: 'hunter2'",
        "deploy --token s3cr3t-value",
        `jwt ${jwt}`,
        "sha 3f786850e387550fdab836ed7e6dc881de23001b",
        "xoxb-1234567890-abcdefghij and AKIAABCDEFGHIJKLMNOP",
        "PGPASSWORD=hunter2-correct psql -h db",
        "NGROK_AUTHTOKEN=2abcDEF34ghi ngrok http 80",
        // Options with a prefix before the secret word, which the bubble has always masked.
        "psql --db-password=hunter2 -h db",
        "wp core install --admin_password=hunter22",
        "sync --api-token=abc123def",
      ].map(redactSecrets),
    ).toEqual([
      "https://***@github.com/acme/shop.git",
      "Authorization: Bearer ***",
      "API_KEY=*** password: ***",
      "deploy --token ***",
      "jwt ***",
      "sha ***",
      "*** and ***",
      "PGPASSWORD=*** psql -h db",
      "NGROK_AUTHTOKEN=*** ngrok http 80",
      "psql --db-password=*** -h db",
      "wp core install --admin_password=***",
      "sync --api-token=***",
    ]);
  });
});
