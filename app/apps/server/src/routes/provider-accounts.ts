import {
  CreateProviderAccountRequest,
  ProviderAccountId,
  ReorderProviderAccountsRequest,
  UpdateProviderAccountRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import type { AppServices } from "../services/container";
import { badRequest, notFound } from "../services/errors";
import { errorResponse, jsonBody } from "./validate";

export function providerAccountRoutes(s: AppServices) {
  return new Hono()
    .onError((error, c) => errorResponse(error, c))
    .get("/", async (c) => c.json(await s.providerAccounts.listWithStatus()))
    .post("/", jsonBody(CreateProviderAccountRequest), async (c) => {
      const created = await s.providerAccounts.createAccount(c.req.valid("json"));
      return c.json(created, 201);
    })
    .post("/reorder", jsonBody(ReorderProviderAccountsRequest), async (c) => {
      const list = await s.providerAccounts.reorderAccounts(c.req.valid("json").orderedIds);
      return c.json(list);
    })
    .post("/probe-all", async (c) => c.json(await s.providerAccounts.probeAllEnabledAccounts()))
    .patch("/:id", jsonBody(UpdateProviderAccountRequest), async (c) => {
      const parsedId = ProviderAccountId.safeParse(c.req.param("id"));
      if (!parsedId.success) throw badRequest("Invalid account id", "invalid_account_id");
      const updated = await s.providerAccounts.updateAccount(parsedId.data, c.req.valid("json"));
      return c.json(updated);
    })
    .delete("/:id", async (c) => {
      const parsedId = ProviderAccountId.safeParse(c.req.param("id"));
      if (!parsedId.success) throw badRequest("Invalid account id", "invalid_account_id");
      const result = await s.providerAccounts.deleteAccount(parsedId.data);
      return c.json(result);
    })
    .post("/:id/probe", async (c) => {
      const parsedId = ProviderAccountId.safeParse(c.req.param("id"));
      if (!parsedId.success) throw badRequest("Invalid account id", "invalid_account_id");
      const probed = await s.providerAccounts.probeAccount(parsedId.data);
      return c.json(probed);
    })
    .post("/:id/login-command", async (c) => {
      const parsedId = ProviderAccountId.safeParse(c.req.param("id"));
      if (!parsedId.success) throw badRequest("Invalid account id", "invalid_account_id");
      const cmd = await s.providerAccounts.loginCommand(parsedId.data);
      if (!cmd) throw notFound("Login command unavailable", "not_found");
      return c.json(cmd);
    });
}
