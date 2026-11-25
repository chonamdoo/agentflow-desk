/**
 * AgentFlow desktop app, main process entry (§17).
 *
 *   AgentFlow [--home <dir>] [--port <n>] [--hidden] [--fake] [agentflow-desk://...]
 *
 * One instance per home directory: a second launch focuses the first (and hands it an
 * `agentflow-desk://` link). The Chromium profile lives in `<home>/desktop`, so an isolated
 * `--home` is a fully separate app (tests rely on this).
 */
import { resolve } from "node:path";
import { DEEP_LINK_SCHEME } from "@codeden/contracts";
import { app } from "electron";
import { DESKTOP_APP_ID, DESKTOP_PRODUCT_NAME } from "../shared/app-identity.mjs";
import { parseLaunchArgs } from "./args";
import { DesktopApp } from "./desktop-app";
import { redactToken } from "./security";
import { homeFiles } from "./server-plan";

declare const __AFDESK_TEST_BUILD__: boolean | undefined;

const args = parseLaunchArgs(process.argv.slice(1));
if (
  process.platform === "darwin" &&
  (!app.isPackaged ||
    process.env.AFDESK_BUILD_VARIANT === "test" ||
    process.env.AFDESK_USE_MOCK_KEYCHAIN === "1" ||
    (typeof __AFDESK_TEST_BUILD__ !== "undefined" && __AFDESK_TEST_BUILD__))
) {
  app.commandLine.appendSwitch("use-mock-keychain");
}
app.setName(DESKTOP_PRODUCT_NAME);
app.setPath("userData", homeFiles(args.home).desktop);
if (process.platform === "win32") app.setAppUserModelId(DESKTOP_APP_ID);

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  // Register `agentflow-desk://` only for installed builds; a development run must not take it over.
  if (app.isPackaged) app.setAsDefaultProtocolClient(DEEP_LINK_SCHEME);
  else if (process.env.CODEDEN_REGISTER_PROTOCOL === "1" && process.argv[1]) {
    app.setAsDefaultProtocolClient(DEEP_LINK_SCHEME, process.execPath, [resolve(process.argv[1])]);
  }

  const desktop = new DesktopApp(args);
  app.on("second-instance", (_event, argv) =>
    desktop.secondInstance(parseLaunchArgs(argv.slice(1))),
  );
  // macOS delivers links (also the one that launched the app) through `open-url`.
  app.on("open-url", (event, url) => {
    event.preventDefault();
    desktop.openLink(url);
  });
  app.on("activate", () => desktop.show());
  app.on("before-quit", (event) => desktop.beforeQuit(event));
  // Closing the last window keeps CodeDen in the tray; Quit is explicit.
  app.on("window-all-closed", () => {});
  app
    .whenReady()
    .then(() => desktop.start())
    .catch((error: unknown) => {
      console.error(redactToken(String(error)));
      // Quitting during startup (the server stops while the window loads) is not a crash:
      // the quit already under way finishes the job.
      if (!desktop.isQuitting) desktop.startupFailed();
    });
}
