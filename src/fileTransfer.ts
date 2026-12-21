import type { HostIconId } from "./hostIcons";

export interface FileEntry {
  name: string;
  path: string;
  kind: "file" | "directory" | "symlink" | "other";
  size: number | null;
  modified: number | null;
}

export interface DirectoryListing {
  path: string;
  parent: string | null;
  entries: FileEntry[];
}

export type FileEvent =
  | { type: "hostSystem"; icon: HostIconId }
  | { type: "hostSystemError"; message: string }
  | {
      type: "auth";
      promptId: string;
      prompt: string;
      kind: "confirm" | "secret" | "text";
      canUseCredential: boolean;
      error?: string;
    }
  | {
      type: "progress";
      transferId: string;
      path: string;
      transferred: number;
      total: number;
    };

export type TransferOutcome =
  | { status: "completed" }
  | { status: "cancelled" }
  | { status: "conflict"; paths: string[] };

type FinishedTransfer = {
  status: "completed" | "cancelled" | "error";
  error?: string;
};

export type TransferJob = {
  id: string;
  connectionId: string;
  direction: "upload" | "download";
  paths: string[];
  destination: string;
  overwrite: boolean;
  status:
    | FinishedTransfer["status"]
    | "queued"
    | "running"
    | "cancelling"
    | "conflict";
  progress?: Extract<FileEvent, { type: "progress" }>;
  conflicts?: string[];
  error?: string;
};

export function isFinishedTransfer(status: TransferJob["status"]): boolean {
  return status === "completed" || status === "cancelled" || status === "error";
}

export function finishTransfers(
  jobs: TransferJob[],
  finish: (job: TransferJob) => FinishedTransfer | undefined,
): TransferJob[] {
  const pending: TransferJob[] = [];
  const history: TransferJob[] = [];
  const finished: TransferJob[] = [];
  for (const job of jobs) {
    if (isFinishedTransfer(job.status)) {
      history.push(job);
      continue;
    }
    const result = finish(job);
    if (result === undefined) pending.push(job);
    else finished.push({ ...job, ...result });
  }
  if (finished.length === 0) return jobs;
  return [...pending, ...history.concat(finished).slice(-50)];
}

const fileNames = new Intl.Collator(undefined, { numeric: true });

export function displayLocalFilePath(path: string): string {
  if (/^\\\\\?\\[A-Za-z]:\\/.test(path)) return path.slice(4);
  if (path.startsWith("\\\\?\\UNC\\")) return "\\\\" + path.slice(8);
  return path;
}

export type FileSort = {
  key: "name" | "size" | "modified";
  direction: "ascending" | "descending";
};

export function sortedFiles(
  entries: FileEntry[],
  { key, direction }: FileSort = { key: "name", direction: "ascending" },
): FileEntry[] {
  const order = direction === "ascending" ? 1 : -1;
  return [...entries].sort((left, right) => {
    if (key === "name") {
      const foldersFirst =
        Number(right.kind === "directory") - Number(left.kind === "directory");
      return foldersFirst || order * fileNames.compare(left.name, right.name);
    }
    const a = key === "size" && left.kind === "directory" ? null : left[key];
    const b = key === "size" && right.kind === "directory" ? null : right[key];
    if (a === null || b === null) return Number(a === null) - Number(b === null);
    return order * (a - b);
  });
}

export function selectFilePaths(
  entries: FileEntry[],
  selected: ReadonlySet<string>,
  path: string,
  anchor: string | null,
  shift: boolean,
  additive: boolean,
): Set<string> {
  if (shift && anchor !== null) {
    const from = entries.findIndex((entry) => entry.path === anchor);
    const to = entries.findIndex((entry) => entry.path === path);
    if (from >= 0 && to >= 0) {
      const next = additive ? new Set(selected) : new Set<string>();
      for (const entry of entries.slice(
        Math.min(from, to),
        Math.max(from, to) + 1,
      ))
        next.add(entry.path);
      return next;
    }
  }
  if (!additive) return new Set([path]);
  const next = new Set(selected);
  if (next.has(path)) next.delete(path);
  else next.add(path);
  return next;
}

export function pointInPane(
  point: { x: number; y: number },
  bounds: { left: number; right: number; top: number; bottom: number },
): boolean {
  return (
    point.x >= bounds.left &&
    point.x < bounds.right &&
    point.y >= bounds.top &&
    point.y < bounds.bottom
  );
}

export function formatFileSize(size: number | null): string {
  if (size === null) return "—";
  if (size < 1024) return `${size} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = size / 1024;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index++;
  }
  return `${value.toFixed(value >= 10 ? 0 : 1)} ${units[index]}`;
}

const fileDate = new Intl.DateTimeFormat(undefined, {
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});
export function formatFileDate(modified: number | null): string {
  return modified === null ? "—" : fileDate.format(new Date(modified * 1000));
}
