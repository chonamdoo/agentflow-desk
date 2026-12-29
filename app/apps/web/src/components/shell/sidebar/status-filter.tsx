export type SidebarStatusFilter = "all" | "running" | "waiting" | "unread";

export interface SidebarStatusCounts {
  readonly all: number;
  readonly running: number;
  readonly waiting: number;
  readonly unread: number;
}
