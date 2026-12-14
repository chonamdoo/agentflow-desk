import "@/lib/zod-jitless";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { AppErrorBoundary } from "@/components/common/app-error-boundary";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, createClient } from "@/lib/api";
import { installClipboardFallback } from "@/lib/clipboard";
import { notifyCopyFailed } from "@/lib/copy";
import { syncDraftRevocation } from "@/lib/draft-revocation";
import { platform } from "@/lib/platform";
import { shouldRetryQuery } from "@/lib/query-retry";
import { startRealtime } from "@/lib/realtime";
import { router } from "@/router";
import { applyLocale, useLocaleStore } from "@/stores/locale";
import { applyTheme, useThemeStore } from "@/stores/theme";
import "./index.css";
import "./touch-targets.css";

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 10_000,
      refetchOnWindowFocus: false,
      retry: shouldRetryQuery,
    },
    mutations: {
      networkMode: "always",
      retry: false,
    },
  },
});
const client = createClient();

applyTheme(useThemeStore.getState().preference);
useThemeStore.subscribe((s) => applyTheme(s.preference));
applyLocale(useLocaleStore.getState().language);
useLocaleStore.subscribe((s) => applyLocale(s.language));
if (client.draftIdentity) syncDraftRevocation(client.draftIdentity.origin);
startRealtime(client, queryClient);
// Phones on the LAN use plain http, where browsers hide the Clipboard API; code block copy
// buttons in rendered markdown call it directly.
installClipboardFallback(notifyCopyFailed);
// `codeden://` links opened while the desktop app runs (§17).
platform.onNavigate((path) => router.history.push(path));

createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <AppErrorBoundary>
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider delayDuration={300}>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    </AppErrorBoundary>
  </StrictMode>,
);
