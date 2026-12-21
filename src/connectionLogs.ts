import type { ConnectionLog } from "./types";

export function sortedConnectionLogs(records: readonly ConnectionLog[]) {
  return [...records].sort((left, right) => right.startedAt - left.startedAt);
}

export function matchesConnectionLog(record: ConnectionLog, query: string) {
  const search = query.toLocaleLowerCase();
  return [
    record.name,
    record.hostname,
    record.username,
    connectionLogAddress(record),
    record.credentialName === null ? "" : record.credentialName,
  ].some((value) => value.toLocaleLowerCase().includes(search));
}

export function connectionLogAddress(record: ConnectionLog) {
  const hostname =
    record.hostname.includes(":") && !record.hostname.startsWith("[")
      ? `[${record.hostname}]`
      : record.hostname;
  return `${record.username}@${hostname}:${record.port}`;
}

export function connectionLogIsActive(record: ConnectionLog) {
  return (
    record.status === "connected" &&
    record.connectedAt !== null &&
    record.endedAt === null
  );
}

export function connectionLogDurationMs(record: ConnectionLog, elapsedMs = 0) {
  return (
    record.activeDurationMs + (connectionLogIsActive(record) ? elapsedMs : 0)
  );
}

export function formatConnectionDuration(durationMs: number) {
  const seconds = Math.floor(durationMs / 1000);
  return [
    Math.floor(seconds / 3600),
    Math.floor(seconds / 60) % 60,
    seconds % 60,
  ]
    .map((value) => String(value).padStart(2, "0"))
    .join(":");
}
