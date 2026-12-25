import { queryOptions } from "@tanstack/react-query";
import { fetchUnifiedConnectors } from "./channels-api";

export const unifiedConnectorsQuery = queryOptions({
  queryKey: ["unified-connectors"],
  queryFn: ({ signal }) => fetchUnifiedConnectors(signal),
});
