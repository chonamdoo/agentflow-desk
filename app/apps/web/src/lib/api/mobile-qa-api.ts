import { z } from "zod";
import type { Fetcher } from "./http";

const TEXT_ENCODER = new TextEncoder();

const MobilePlatformSchema = z.enum(["android", "ios"]);
export type MobilePlatform = z.infer<typeof MobilePlatformSchema>;

const MobileDeviceSchema = z.object({
  platform: MobilePlatformSchema,
  deviceId: z.string().min(1),
  name: z.string(),
  state: z.string(),
  canTouch: z.boolean(),
  touchBlockedReason: z.string().optional(),
  canBoot: z.boolean().optional(),
  bootBlockedReason: z.string().optional(),
});
export type MobileDevice = z.infer<typeof MobileDeviceSchema>;

const MobileDevicesResponseSchema = z.object({
  devices: z.array(MobileDeviceSchema),
});
export type MobileDevicesResponse = z.infer<typeof MobileDevicesResponseSchema>;

const UiNodeBoundsSchema = z.object({
  left: z.number(),
  top: z.number(),
  right: z.number(),
  bottom: z.number(),
  centerX: z.number(),
  centerY: z.number(),
});
export type UiNodeBounds = z.infer<typeof UiNodeBoundsSchema>;

const UiNodeSchema = z.object({
  text: z.string(),
  contentDesc: z.string(),
  resourceId: z.string(),
  className: z.string(),
  packageName: z.string(),
  bounds: UiNodeBoundsSchema,
  clickable: z.boolean(),
  enabled: z.boolean(),
  focused: z.boolean(),
  scrollable: z.boolean(),
});
export type UiNode = z.infer<typeof UiNodeSchema>;

const MobileHierarchyResponseSchema = z.object({
  deviceId: z.string(),
  nodeCount: z.number().int().nonnegative(),
  truncated: z.boolean(),
  nodes: z.array(UiNodeSchema),
  isAfRunDone: z.literal(false),
});
export type MobileHierarchyResponse = z.infer<typeof MobileHierarchyResponseSchema>;

const ANDROID_PACKAGE_RE = /^[a-zA-Z][a-zA-Z0-9_]*(\.[a-zA-Z][a-zA-Z0-9_]*)+$/;
const ANDROID_ACTIVITY_RE = /^[a-zA-Z0-9_.$]+$/;
const PRINTABLE_ASCII_RE = /^[\x20-\x7e]+$/;

export function isValidAndroidPackage(pkg: string): boolean {
  const bytes = TEXT_ENCODER.encode(pkg).length;
  return bytes >= 3 && bytes <= 128 && ANDROID_PACKAGE_RE.test(pkg);
}

function isValidAndroidActivity(activity: string): boolean {
  const bytes = TEXT_ENCODER.encode(activity).length;
  return bytes >= 1 && bytes <= 128 && ANDROID_ACTIVITY_RE.test(activity);
}

const UiSelectorSchema = z
  .strictObject({
    text: z.string().min(1).optional(),
    contentDesc: z.string().min(1).optional(),
    resourceId: z.string().min(1).optional(),
    className: z.string().min(1).optional(),
    packageName: z.string().min(1).optional(),
  })
  .refine(
    (s) =>
      s.text !== undefined ||
      s.contentDesc !== undefined ||
      s.resourceId !== undefined ||
      s.className !== undefined ||
      s.packageName !== undefined,
    { message: "Selector requires at least one non-empty field" },
  );
export type UiSelector = z.infer<typeof UiSelectorSchema>;

const ScrollDirectionSchema = z.enum(["up", "down", "left", "right"]);
export type ScrollDirection = z.infer<typeof ScrollDirectionSchema>;

const PrintableAsciiInputSchema = z.string().refine((value) => {
  const bytes = TEXT_ENCODER.encode(value).length;
  return bytes >= 1 && bytes <= 4096 && PRINTABLE_ASCII_RE.test(value);
}, "Input text must be printable ASCII (1-4096 bytes)");

const AndroidPackageSchema = z
  .string()
  .refine(isValidAndroidPackage, "Invalid Android package name");

const AndroidActivitySchema = z
  .string()
  .refine(isValidAndroidActivity, "Invalid Android activity name");

export const ElementActionRequestSchema = z.discriminatedUnion("action", [
  z.strictObject({
    action: z.literal("tap"),
    selector: UiSelectorSchema,
  }),
  z.strictObject({
    action: z.literal("input"),
    selector: UiSelectorSchema,
    inputText: PrintableAsciiInputSchema,
  }),
  z.strictObject({
    action: z.literal("wait"),
    selector: UiSelectorSchema,
    timeoutMs: z.number().int().min(100).max(15_000).optional(),
    pollIntervalMs: z.number().int().min(50).max(2_000).optional(),
  }),
  z.strictObject({
    action: z.literal("scroll"),
    selector: UiSelectorSchema,
    direction: ScrollDirectionSchema.optional(),
    maxSwipes: z.number().int().min(1).max(10).optional(),
  }),
  z.strictObject({
    action: z.literal("launch_app"),
    package: AndroidPackageSchema,
    activity: AndroidActivitySchema.optional(),
  }),
]);
export type ElementActionRequest = z.infer<typeof ElementActionRequestSchema>;

const ElementActionBaseResponse = {
  ok: z.literal(true),
  deviceId: z.string(),
  isAfRunDone: z.literal(false),
};

const ElementActionResponseSchema = z.discriminatedUnion("action", [
  z.object({
    ...ElementActionBaseResponse,
    action: z.literal("tap"),
    matched: UiNodeSchema,
    tapped: z.object({ x: z.number(), y: z.number() }),
  }),
  z.object({
    ...ElementActionBaseResponse,
    action: z.literal("input"),
    matched: UiNodeSchema,
    tapped: z.object({ x: z.number(), y: z.number() }),
  }),
  z.object({
    ...ElementActionBaseResponse,
    action: z.literal("wait"),
    matched: UiNodeSchema,
    attempts: z.number().int().nonnegative(),
  }),
  z.object({
    ...ElementActionBaseResponse,
    action: z.literal("scroll"),
    matched: UiNodeSchema,
    swipes: z.number().int().nonnegative(),
  }),
  z.object({
    ...ElementActionBaseResponse,
    action: z.literal("launch_app"),
    package: z.string(),
    activity: z.string().nullable(),
  }),
]);
export type ElementActionResponse = z.infer<typeof ElementActionResponseSchema>;

const MobileBaselineResponseSchema = z.object({
  ok: z.literal(true),
  deviceId: z.string(),
  capturedAtMs: z.number(),
  screenshotBytes: z.number().int().nonnegative(),
  nodeCount: z.number().int().nonnegative(),
  truncated: z.boolean(),
  isAfRunDone: z.literal(false),
});
export type MobileBaselineResponse = z.infer<typeof MobileBaselineResponseSchema>;

const MobileCompareResponseSchema = z.object({
  deviceId: z.string(),
  baselineCapturedAtMs: z.number(),
  comparedAtMs: z.number(),
  pixelThreshold: z.number(),
  pixelChangeRatio: z.number(),
  changedPixels: z.number().int().nonnegative(),
  totalPixels: z.number().int().nonnegative(),
  dimensionsChanged: z.boolean(),
  baselineWidth: z.number().int().nonnegative(),
  baselineHeight: z.number().int().nonnegative(),
  currentWidth: z.number().int().nonnegative(),
  currentHeight: z.number().int().nonnegative(),
  addedCount: z.number().int().nonnegative(),
  removedCount: z.number().int().nonnegative(),
  addedElements: z.array(UiNodeSchema),
  removedElements: z.array(UiNodeSchema),
  isAfRunDone: z.literal(false),
});
export type MobileCompareResponse = z.infer<typeof MobileCompareResponseSchema>;

const MobileFrameStatsResponseSchema = z.object({
  deviceId: z.string(),
  package: z.string(),
  hasFrames: z.boolean(),
  status: z.enum(["collected", "no_frames_recorded"]),
  totalFrames: z.number().int().nonnegative(),
  jankyFrames: z.number().int().nonnegative(),
  jankRatio: z.number(),
  p50Ms: z.number(),
  p90Ms: z.number(),
  p95Ms: z.number(),
  p99Ms: z.number(),
  maxMs: z.number(),
  avgMs: z.number(),
  isAfRunDone: z.literal(false),
});
export type MobileFrameStatsResponse = z.infer<typeof MobileFrameStatsResponseSchema>;

export interface MobileQaApi {
  listMobileDevices(opts?: { readonly signal?: AbortSignal }): Promise<MobileDevicesResponse>;
  getMobileHierarchy(
    platform: MobilePlatform,
    deviceId: string,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<MobileHierarchyResponse>;
  performMobileElementAction(
    platform: MobilePlatform,
    deviceId: string,
    request: ElementActionRequest,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<ElementActionResponse>;
  captureMobileBaseline(
    platform: MobilePlatform,
    deviceId: string,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<MobileBaselineResponse>;
  compareMobileBaseline(
    platform: MobilePlatform,
    deviceId: string,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<MobileCompareResponse>;
  getMobileFrameStats(
    platform: MobilePlatform,
    deviceId: string,
    pkg: string,
    opts?: { readonly signal?: AbortSignal },
  ): Promise<MobileFrameStatsResponse>;
}

const enc = encodeURIComponent;

function devicePath(platform: MobilePlatform, deviceId: string, suffix: string): string {
  return `/qa/mobile/devices/${enc(platform)}/${enc(deviceId)}/${suffix}`;
}

export function httpMobileQaApi(http: Fetcher): MobileQaApi {
  return {
    listMobileDevices(opts) {
      return http.get("/qa/mobile/devices", MobileDevicesResponseSchema.parse, opts);
    },
    getMobileHierarchy(platform, deviceId, opts) {
      return http.get(
        devicePath(platform, deviceId, "hierarchy"),
        MobileHierarchyResponseSchema.parse,
        opts,
      );
    },
    performMobileElementAction(platform, deviceId, request, opts) {
      const validated = ElementActionRequestSchema.parse(request);
      return http.post(
        devicePath(platform, deviceId, "element-action"),
        validated,
        ElementActionResponseSchema.parse,
        opts,
      );
    },
    captureMobileBaseline(platform, deviceId, opts) {
      return http.post(
        devicePath(platform, deviceId, "baseline"),
        {},
        MobileBaselineResponseSchema.parse,
        opts,
      );
    },
    compareMobileBaseline(platform, deviceId, opts) {
      return http.post(
        devicePath(platform, deviceId, "compare"),
        {},
        MobileCompareResponseSchema.parse,
        opts,
      );
    },
    getMobileFrameStats(platform, deviceId, pkg, opts) {
      const validPkg = AndroidPackageSchema.parse(pkg.trim());
      return http.get(
        devicePath(platform, deviceId, `framestats/${enc(validPkg)}`),
        MobileFrameStatsResponseSchema.parse,
        opts,
      );
    },
  };
}

export function mockMobileQaApi(): MobileQaApi {
  const sampleNode: UiNode = {
    text: "Continue",
    contentDesc: "Continue button",
    resourceId: "com.example.app:id/continue_btn",
    className: "android.widget.Button",
    packageName: "com.example.app",
    bounds: { left: 40, top: 800, right: 320, bottom: 880, centerX: 180, centerY: 840 },
    clickable: true,
    enabled: true,
    focused: false,
    scrollable: false,
  };
  let baselineCapturedAtMs: number | null = null;
  return {
    async listMobileDevices() {
      return {
        devices: [
          {
            platform: "android",
            deviceId: "emulator-5554",
            name: "Pixel 7 API 34",
            state: "booted",
            canTouch: true,
          },
          {
            platform: "ios",
            deviceId: "sim-ios-1",
            name: "iPhone 16 Simulator",
            state: "booted",
            canTouch: false,
            touchBlockedReason: "iOS simulator inspection is not built yet",
          },
        ],
      };
    },
    async getMobileHierarchy(_platform, deviceId) {
      return {
        deviceId,
        nodeCount: 1,
        truncated: false,
        nodes: [sampleNode],
        isAfRunDone: false,
      };
    },
    async performMobileElementAction(_platform, deviceId, request) {
      const validated = ElementActionRequestSchema.parse(request);
      switch (validated.action) {
        case "tap":
          return {
            ok: true,
            deviceId,
            action: "tap",
            matched: sampleNode,
            tapped: { x: sampleNode.bounds.centerX, y: sampleNode.bounds.centerY },
            isAfRunDone: false,
          };
        case "input":
          return {
            ok: true,
            deviceId,
            action: "input",
            matched: sampleNode,
            tapped: { x: sampleNode.bounds.centerX, y: sampleNode.bounds.centerY },
            isAfRunDone: false,
          };
        case "wait":
          return {
            ok: true,
            deviceId,
            action: "wait",
            matched: sampleNode,
            attempts: 1,
            isAfRunDone: false,
          };
        case "scroll":
          return {
            ok: true,
            deviceId,
            action: "scroll",
            matched: sampleNode,
            swipes: 1,
            isAfRunDone: false,
          };
        case "launch_app":
          return {
            ok: true,
            deviceId,
            action: "launch_app",
            package: validated.package,
            activity: validated.activity ?? null,
            isAfRunDone: false,
          };
      }
    },
    async captureMobileBaseline(_platform, deviceId) {
      baselineCapturedAtMs = Date.now();
      return {
        ok: true,
        deviceId,
        capturedAtMs: baselineCapturedAtMs,
        screenshotBytes: 12_288,
        nodeCount: 1,
        truncated: false,
        isAfRunDone: false,
      };
    },
    async compareMobileBaseline(_platform, deviceId) {
      const capturedAt = baselineCapturedAtMs ?? Date.now() - 1000;
      return {
        deviceId,
        baselineCapturedAtMs: capturedAt,
        comparedAtMs: Date.now(),
        pixelThreshold: 0.01,
        pixelChangeRatio: 0,
        changedPixels: 0,
        totalPixels: 100_000,
        dimensionsChanged: false,
        baselineWidth: 1080,
        baselineHeight: 2400,
        currentWidth: 1080,
        currentHeight: 2400,
        addedCount: 0,
        removedCount: 0,
        addedElements: [],
        removedElements: [],
        isAfRunDone: false,
      };
    },
    async getMobileFrameStats(_platform, deviceId, pkg) {
      const validPkg = AndroidPackageSchema.parse(pkg.trim());
      return {
        deviceId,
        package: validPkg,
        hasFrames: true,
        status: "collected",
        totalFrames: 120,
        jankyFrames: 2,
        jankRatio: 2 / 120,
        p50Ms: 8.1,
        p90Ms: 12.4,
        p95Ms: 14.8,
        p99Ms: 18.2,
        maxMs: 21.0,
        avgMs: 9.2,
        isAfRunDone: false,
      };
    },
  };
}
