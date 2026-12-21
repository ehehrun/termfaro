import type {
  Host,
  LocalTerminal,
  SavedWorkspace,
  SerialConnection,
} from "./types";

export type ConnectionSortField = "createdAt" | "lastUsedAt";
export type ConnectionSortDirection = "asc" | "desc";
export const defaultConnectionSortField: ConnectionSortField = "lastUsedAt";

export function sortedConnections<
  T extends Host | LocalTerminal | SerialConnection | SavedWorkspace,
>(
  connections: readonly T[],
  field: ConnectionSortField = defaultConnectionSortField,
  direction: ConnectionSortDirection = "desc",
): T[] {
  return [...connections].sort((left, right) => {
    const leftTime = left[field];
    const rightTime = right[field];
    if (leftTime === undefined) return rightTime === undefined ? 0 : 1;
    if (rightTime === undefined) return -1;
    return direction === "asc" ? leftTime - rightTime : rightTime - leftTime;
  });
}
