import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { DEEP_LINK_SCHEME, deepLinkUrl, parseDeepLink } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { buildThirdPartyNotices } from "../../../scripts/generate-third-party-notices.mjs";
import {
  DESKTOP_APP_ID,
  DESKTOP_COPYRIGHT,
  DESKTOP_DEEP_LINK_SCHEME,
  DESKTOP_HOMEPAGE,
  DESKTOP_PRODUCT_NAME,
  DESKTOP_REPO_NAME,
  DESKTOP_REPO_OWNER,
} from "../src/shared/app-identity.mjs";

const appRoot = resolve(import.meta.dirname, "../../..");

describe("M5 C25 branding, identifiers, and third-party notices", () => {
  it("uses agentflow-desk scheme and provisional appId across contracts and builder config", async () => {
    expect(DESKTOP_APP_ID).toBe("io.github.chonamdoo.agentflow-desk");
    expect(DESKTOP_PRODUCT_NAME).toBe("AgentFlow Desk");
    expect(DEEP_LINK_SCHEME).toBe("agentflow-desk");
    expect(DESKTOP_DEEP_LINK_SCHEME).toBe(DEEP_LINK_SCHEME);

    expect(parseDeepLink("agentflow-desk://inbox")).toEqual({ kind: "inbox" });
    expect(parseDeepLink("codeden://inbox")).toBeNull();
    expect(deepLinkUrl({ kind: "inbox" })).toBe("agentflow-desk://inbox");

    const cfgPath = "../electron-builder.config.mjs";
    const { default: builderConfig } = (await import(cfgPath)) as {
      default: {
        appId: string;
        productName: string;
        copyright: string;
        protocols: Array<{ name: string; schemes: string[] }>;
        publish: Array<{ provider: string; owner: string; repo: string }>;
        extraResources?: Array<{ from: string; to: string }>;
        linux: { executableName: string; maintainer: string };
        deb: { artifactName: string };
      };
    };

    expect(builderConfig.appId).toBe(DESKTOP_APP_ID);
    expect(builderConfig.appId).not.toContain("codeden");
    expect(builderConfig.productName).toBe(DESKTOP_PRODUCT_NAME);
    expect(builderConfig.copyright).toBe(DESKTOP_COPYRIGHT);
    expect(builderConfig.copyright).toContain("Leon van Zyl");
    expect(builderConfig.protocols).toEqual([
      { name: DESKTOP_PRODUCT_NAME, schemes: [DEEP_LINK_SCHEME] },
    ]);
    expect(builderConfig.publish[0]).toMatchObject({
      provider: "github",
      owner: DESKTOP_REPO_OWNER,
      repo: DESKTOP_REPO_NAME,
    });
    expect(builderConfig.linux.executableName).toBe("agentflow-desk");
    expect(builderConfig.deb.artifactName).toMatch(/^agentflow-desk_/);
    expect(
      builderConfig.extraResources?.some((entry) => entry.to === "THIRD_PARTY_NOTICES.txt"),
    ).toBe(true);
  });

  it("does not leave dev.codeden.app or codeden:// in main process sources or desktop homepage", () => {
    const mainTs = readFileSync(resolve(import.meta.dirname, "../src/main/main.ts"), "utf8");
    const desktopAppTs = readFileSync(
      resolve(import.meta.dirname, "../src/main/desktop-app.ts"),
      "utf8",
    );
    expect(mainTs).toContain("DESKTOP_APP_ID");
    expect(mainTs).not.toContain("dev.codeden.app");
    expect(desktopAppTs).not.toContain("leonvanzyl/codeden");
    expect(DESKTOP_HOMEPAGE).toBe("https://github.com/chonamdoo/agentflow-desk");
  });

  it("ships deterministic THIRD_PARTY_NOTICES.txt covering CodeDen MIT, agentFlow MIT, JS and Rust deps", () => {
    const noticesPath = resolve(appRoot, "THIRD_PARTY_NOTICES.txt");
    expect(existsSync(noticesPath)).toBe(true);
    const notices = readFileSync(noticesPath, "utf8");

    expect(notices).toContain("AgentFlow Desk Third-Party Notices");
    expect(notices).toContain("Copyright (c) 2026 Leon van Zyl");
    expect(notices).toContain("Copyright (c) 2026 조남두");
    expect(notices).toContain("JavaScript / Node Packages");
    expect(notices).toContain("Rust Crates (agentFlow / af)");
    expect(notices).toContain("electron@");
    expect(notices).toContain("serde@");
    expect(notices).not.toContain("/Users/");
    expect(notices).not.toContain("/private/tmp/");
  });

  it("generates deterministic notices output regardless of input ordering", () => {
    const npmA = {
      MIT: [
        { name: "zeta", versions: ["1.0.0"], license: "MIT", homepage: "https://zeta.test" },
        { name: "alpha", versions: ["2.0.0", "1.0.0"], license: "MIT", author: "A" },
      ],
    };
    const npmB = {
      MIT: [
        { name: "alpha", versions: ["1.0.0", "2.0.0"], license: "MIT", author: "A" },
        { name: "zeta", versions: ["1.0.0"], license: "MIT", homepage: "https://zeta.test" },
      ],
    };
    const cargoA = {
      packages: [
        { name: "local-crate", version: "0.1.0", license: "MIT", source: null },
        { name: "tokio", version: "1.40.0", license: "MIT", source: "registry+x", repository: "r" },
        { name: "anyhow", version: "1.0.90", license: "MIT OR Apache-2.0", source: "registry+x" },
      ],
    };
    const cargoB = {
      packages: [...cargoA.packages].reverse(),
    };

    const out1 = buildThirdPartyNotices({
      codeDenLicense: "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
      agentFlowLicense: "MIT License\n\nCopyright (c) 2026 조남두\n",
      npmLicensesJson: npmA,
      cargoMetadataJson: cargoA,
    });
    const out2 = buildThirdPartyNotices({
      codeDenLicense: "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
      agentFlowLicense: "MIT License\n\nCopyright (c) 2026 조남두\n",
      npmLicensesJson: npmB,
      cargoMetadataJson: cargoB,
    });

    expect(out1).toBe(out2);
    expect(out1.indexOf("alpha@1.0.0")).toBeLessThan(out1.indexOf("alpha@2.0.0"));
    expect(out1.indexOf("alpha@2.0.0")).toBeLessThan(out1.indexOf("zeta@1.0.0"));
    expect(out1.indexOf("anyhow@1.0.90")).toBeLessThan(out1.indexOf("tokio@1.40.0"));
    expect(out1).not.toContain("local-crate");
  });
});
