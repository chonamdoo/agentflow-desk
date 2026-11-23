import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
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

const desktopRoot = resolve(import.meta.dirname, "..");
const appRoot = resolve(desktopRoot, "../..");

function listFilesRecursive(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...listFilesRecursive(full));
    else if (entry.isFile()) out.push(full);
  }
  return out;
}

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
    expect(builderConfig.extraResources?.some((entry) => entry.to === "LICENSE")).toBe(true);
  });

  it("no-codeden-branding: built desktop/server/web bundle omits codeden.app, leonvanzyl/codeden, and codeden://", () => {
    const distDir = join(desktopRoot, "dist");
    expect(existsSync(join(distDir, "main.js"))).toBe(true);
    expect(existsSync(join(distDir, "server.js"))).toBe(true);
    expect(existsSync(join(distDir, "web", "index.html"))).toBe(true);

    const files = listFilesRecursive(distDir).filter(
      (file) =>
        (file.endsWith(".js") ||
          file.endsWith(".cjs") ||
          file.endsWith(".mjs") ||
          file.endsWith(".html") ||
          file.endsWith(".css")) &&
        !file.endsWith(".map"),
    );
    expect(files.length).toBeGreaterThan(0);

    const forbidden = [
      /leonvanzyl\/codeden/i,
      /dev\.codeden\.app/i,
      /www\.codeden\.app/i,
      /codeden\.app/i,
      /codeden:\/\//i,
    ];
    for (const file of files) {
      const text = readFileSync(file, "utf8");
      for (const pattern of forbidden) {
        expect(text, `${file} matched ${pattern}`).not.toMatch(pattern);
      }
    }

    const indexHtml = readFileSync(join(distDir, "web", "index.html"), "utf8");
    expect(indexHtml).toContain("<title>AgentFlow Desk</title>");
    expect(indexHtml).not.toContain("CodeDen");
    expect(DESKTOP_HOMEPAGE).toBe("https://github.com/chonamdoo/agentflow-desk");
  });

  it("notices-present: built bundle ships THIRD_PARTY_NOTICES.txt and LICENSE with required copyrights", () => {
    const distNoticesPath = join(desktopRoot, "dist", "THIRD_PARTY_NOTICES.txt");
    const distLicensePath = join(desktopRoot, "dist", "LICENSE");
    const rootNoticesPath = join(appRoot, "THIRD_PARTY_NOTICES.txt");
    expect(existsSync(distNoticesPath)).toBe(true);
    expect(existsSync(distLicensePath)).toBe(true);
    expect(existsSync(rootNoticesPath)).toBe(true);

    const distLicense = readFileSync(distLicensePath, "utf8");
    expect(distLicense).toContain("MIT License");
    expect(distLicense).toContain("Copyright (c) 2026 Leon van Zyl");

    const notices = readFileSync(distNoticesPath, "utf8");
    expect(notices).toBe(readFileSync(rootNoticesPath, "utf8"));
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
