import {
  McpCustomInstallRequest,
  McpCustomPreviewTestRequest,
  McpMarketplaceInstallEnvelope,
  McpOAuthTokenInput,
  McpServerTestResult,
} from "@codeden/contracts";
import { serverOrigin } from "@/lib/api";
import { createFetcher } from "./http";

const enc = encodeURIComponent;
const http = () => createFetcher(serverOrigin);

export const testCustomMcp = (req: McpCustomPreviewTestRequest) =>
  http().post("/mcp-marketplace/preview-test", McpCustomPreviewTestRequest.parse(req), (v) =>
    McpServerTestResult.parse(v),
  );

export const installCustomMcp = (req: McpCustomInstallRequest) =>
  http().post("/mcp-marketplace/install", McpCustomInstallRequest.parse(req), (v) =>
    McpMarketplaceInstallEnvelope.parse(v),
  );

export const saveMcpOAuthToken = (installId: string, oauth: McpOAuthTokenInput) =>
  http().post(
    `/mcp-marketplace/installs/${enc(installId)}/oauth/token`,
    { confirmedByOwner: true, oauth: McpOAuthTokenInput.parse(oauth) },
    () => null,
  );

export const refreshMcpOAuthToken = (installId: string) =>
  http().post(`/mcp-marketplace/installs/${enc(installId)}/oauth/refresh`, {}, () => null);
