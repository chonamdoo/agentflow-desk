import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("decision metrics summary returns empty baseline and validates query params on real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const res = await page.request.get(`${server.url}/api/decision-metrics/summary`, { headers });
    expect(res.status()).toBe(200);
    const summary = (await res.json()) as Record<string, unknown>;
    expect(summary).toMatchObject({
      cardCount: 0,
      claimsTotal: 0,
      claimsGrounded: 0,
      unverifiedCount: 0,
      unverifiedPerCard: null,
      commandOutputRatio: null,
      recommendedMatchRate: null,
    });

    const badSurface = await page.request.get(
      `${server.url}/api/decision-metrics/summary?surface=invalid`,
      { headers },
    );
    expect(badSurface.status()).toBe(400);
    expect((await badSurface.json()).error?.code).toBe("invalid_surface");

    const badSince = await page.request.get(
      `${server.url}/api/decision-metrics/summary?since=not-a-number`,
      { headers },
    );
    expect(badSince.status()).toBe(400);
    expect((await badSince.json()).error?.code).toBe("invalid_since");
  } finally {
    await server.stop();
  }
});

test("decision metrics returns 404 decision_metrics_disabled when AFDESK_B_OFF=1", async ({
  page,
}) => {
  const server = await startE2eServer({
    env: (_base, env) => ({
      ...env,
      AFDESK_B_OFF: "1",
    }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const res = await page.request.get(`${server.url}/api/decision-metrics/summary`, { headers });
    expect(res.status()).toBe(404);
    expect((await res.json()).error?.code).toBe("decision_metrics_disabled");
  } finally {
    await server.stop();
  }
});
