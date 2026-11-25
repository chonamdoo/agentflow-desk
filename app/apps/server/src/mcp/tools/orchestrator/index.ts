import type { AnyServerTool } from "../../define";
import { getAllStatus } from "./afdesk";
import { dispatchBot, listBots } from "./bots";
import { askPm, getOverview, listInbox, messagePm } from "./messaging";
import { createProject, listProjects, updateProject } from "./projects";

/** Orchestrator tools (§8.3). */
export const orchestratorTools: AnyServerTool[] = [
  getAllStatus,
  getOverview,
  listProjects,
  createProject,
  updateProject,
  messagePm,
  askPm,
  listInbox,
  listBots,
  dispatchBot,
];
