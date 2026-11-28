import type {
  SkillLockBody,
  SkillLockFileEntry,
  SkillLockProvenance,
  SkillLockSource,
  SkillLockTree,
} from "@codeden/contracts";

export interface EmbeddedReviewedRelease {
  readonly id: string;
  readonly tier: "desk";
  readonly version: string;
  readonly source: SkillLockSource;
  readonly files: readonly SkillLockFileEntry[];
  readonly tree: SkillLockTree;
  readonly body: SkillLockBody;
  readonly toolPolicy: readonly string[];
  readonly license: string;
  readonly provenance: SkillLockProvenance;
  readonly revoked: boolean;
  readonly skillMdBase64: string;
}

export const REVIEWED_RELEASES: readonly EmbeddedReviewedRelease[] = [
  {
    id: "qa-summary",
    tier: "desk",
    version: "1.0.0",
    source: {
      path: "skills/desk/qa-summary/1.0.0",
      baseCommit: "4c74f1885b21c5440cfb7eb2562b8dd2f66a9cf0",
    },
    files: [
      {
        relPath: "SKILL.md",
        sha256: "71be67d1972f1e344e8ed802190d03f58fb9640a1d594d1a06df5bb293973382",
        bytes: 1494,
      },
    ],
    tree: {
      algo: "desk-tree-v1",
      sha256: "b02b2b1eecf20b04b84805a13babf4016cca35fd2f1ff21751061c04112dc520",
    },
    body: {
      algo: "desk-body-v1",
      sha256: "fe8ff6c3a228b447d26e35446c46728af6e9bbd7714ffec79f8bae7b5da206ef",
      bytes: 1305,
    },
    toolPolicy: ["get_qa_request"],
    license: "MIT",
    provenance: {
      origin: "agentflow-desk",
      upstream: null,
    },
    revoked: false,
    skillMdBase64:
      "LS0tCm5hbWU6IHFhLXN1bW1hcnkKZGVzY3JpcHRpb246IFFBIOyalOyyrSDqsrDqs7zrpbwg7J296riwIOyghOyaqeycvOuhnCDsobDtmoztlbQg7ZSM656r7Y+867OEIOyDge2DnOyZgCDsoITssrQg7YyQ7KCV7J2EIOyalOyVve2VqeuLiOuLpC4KbGljZW5zZTogTUlUCm1ldGFkYXRhOgogIHZlcnNpb246ICIxLjAuMCIKLS0tCgojIFFBIOyalOyVvSAoYHFhLXN1bW1hcnlgKQoKMS4gUUEg7JqU7LKtIElE6rCAIOyjvOyWtOyngOuptCBgZ2V0X3FhX3JlcXVlc3RgIOuPhOq1rOulvCBgeyJyZXF1ZXN0SWQiOiAiPGlkPiJ9YCDsnbjsnpDrp4zsnLzroZwg7Zi47Lac7ZW0IOydveq4sCDsoITsmqkg7JqU7JW97J2EIOyhsO2ajO2VmOyEuOyalC4g7LaU6rCAIOyduOyekOuCmCDri6Trpbgg64+E6rWs64qUIO2YuOy2nO2VmOyngCDrp4jshLjsmpQuCjIuIO2VhOyImCDtlIzrnqvtj7woYGFuZHJvaWRgLCBgaW9zYCkg6rCB6rCB7J2YIOy1nOyLoCDsi5zrj4Qg67KI7Zi4LCDsg4Htg5wsIO2MkOygleydhCDrtoTrpqztlbTshJwg67O06rOg7ZWY7IS47JqULgozLiDsoITssrQg7YyQ7KCV7J2AIOuqqOuToCDtlYTsiJgg7ZSM656r7Y+87J2YIOy1nOyLoCDsi5zrj4TqsIAgYHJlcG9ydGVkYCDsg4Htg5zsnZggYFBBU1Ng7J206rOgIOustOqysOyEsSDsmKTrpZjqsIAg7JeG7J2EIOuVjOunjCBgUEFTU2DsnoXri4jri6QuIOyasOyEoOyInOychOuKlCBgRkFJTGAgPiBgQkxPQ0tFRGAgPiBgdW5rbm93bmAgPiBgcXVldWVkYOydtOupsCwg7IOB7YOc7JmAIOqysOqzvOqwgCDrqqjsiJzsnbTrqbQgYGludGVncml0eV9lcnJvcmAo7YyQ7KCVIOu2iOqwgCnroZwg67O06rOg7ZWY7IS47JqULgo0LiBgZHJhZnRgIOyalOyyreydgCDslYTsp4Eg7Iuk7ZaJ65CcIFFB6rCAIOyXhuycvOuvgOuhnCDsoITssrTrpbwg66+47ZmV7KCV7Jy866GcIOuztOqzoO2VmOqzoCwgYGNsb3NlZGAg7JqU7LKt7J2AIOuLq+2ejCDsmpTssq3snoTsnYQg7ZWo6ruYIO2RnOyLnO2VmOyEuOyalC4KNS4g7ZiE7J6sIO2ZmOqyveyXkCBRQSDsobDtmowg64+E6rWs6rCAIOyXhuuLpOuptCDsobDtmozrpbwg7Iuc64+E7ZWY6rGw64KYIGBQQVNTYOulvCDsp4DslrTrgrTsp4Ag66eI7IS47JqULiDsgqzsmqnsnpDqsIAg7KeB7KCRIOu2meyXrCDspIAgUUEg6rKw6rO866eMIOqwmeydgCDqt5zsuZko6rCBIO2VhOyImCDtlIzrnqvtj7zsnYQg67aE66as7ZW0IOuztOqzoO2VmOqzoCwg66qo65OgIO2VhOyImCDtlIzrnqvtj7zsnbQg7Ya16rO87ZWcIOqyveyasOyXkOunjCDsoITssrQgYFBBU1Ng66GcIO2MkOyglSnsnLzroZwg7JqU7JW97ZWY6rOgLCDrtpnsl6wg7KSAIOqysOqzvOqwgCDsl4bsnLzrqbQgIuuvuO2ZleyglSLsnbTrnbzqs6Ag64u17ZWY7IS47JqULgo2LiDrqqjrk6AgUUEg7JqU7JW9IOydkeuLteydmCDrgZ3sl5DripQg67CY65Oc7IucICLsnbQg6rKw6rO864qUIGBhZmAgYHJ1bi5kb25lYOydtCDslYTri4jsl5DsmpQi66W8IOu2meydtOyEuOyalC4K",
  },
];
