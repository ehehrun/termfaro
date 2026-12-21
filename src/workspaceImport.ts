import type { Host, HostGroup, SavedWorkspaceNode, Workspace } from "./types";
import type { MessageKey } from "./i18n";

const fields = [
  "hosts",
  "snippets",
  "tunnels",
  "localTerminals",
  "serialConnections",
  "savedWorkspaces",
  "healthScans",
] as const;
type Field = (typeof fields)[number];
type Entry = NonNullable<Workspace[Field]>[number];
type Translator = (key: MessageKey) => string;
export type ImportChoice = "existing" | "incoming";
export interface ImportConflict {
  key: string;
  field: Field | "groups";
  existing: Entry | HostGroup;
  incoming: Entry | HostGroup;
}
export interface WorkspaceImportPlan {
  current: Workspace;
  incoming: Workspace;
  conflicts: ImportConflict[];
  targets: Map<string, Entry>;
}

function equal(left: unknown, right: unknown): boolean {
  if (left === right) return true;
  if (
    left === null ||
    right === null ||
    typeof left !== "object" ||
    typeof right !== "object"
  )
    return false;
  if (Array.isArray(left) || Array.isArray(right)) {
    return (
      Array.isArray(left) &&
      Array.isArray(right) &&
      left.length === right.length &&
      left.every((value, i) => equal(value, right[i]))
    );
  }
  const a = left as Record<string, unknown>;
  const b = right as Record<string, unknown>;
  const keys = Object.keys(a);
  return (
    keys.length === Object.keys(b).length &&
    keys.every((key) => Object.hasOwn(b, key) && equal(a[key], b[key]))
  );
}

// Authentication and display settings may differ for the same destination.
function destination(host: Host): string {
  return JSON.stringify([
    host.protocol ?? "ssh",
    host.hostname,
    host.port,
    host.username,
    host.proxyJump,
    host.jumpserver === undefined
      ? null
      : [host.jumpserver.asset, host.jumpserver.username],
  ]);
}

function choiceKey(field: Field | "groups", id: string): string {
  return JSON.stringify([field, id]);
}

export function planWorkspaceImport(
  current: Workspace,
  incoming: Workspace,
  t: Translator = (key) => key,
): WorkspaceImportPlan {
  const stored = new Map<string, { field: Field; entry: Entry }>();
  for (const field of fields) {
    for (const entry of current[field] ?? [])
      stored.set(entry.id, { field, entry });
  }
  const hosts = new Map<string, Host[]>();
  for (const host of current.hosts) {
    const key = destination(host);
    const matches = hosts.get(key);
    if (matches) matches.push(host);
    else hosts.set(key, [host]);
  }
  const targets = new Map<string, Entry>();
  const conflicts: ImportConflict[] = [];
  const matched = new Set<string>();
  for (const field of fields) {
    for (const entry of incoming[field] ?? []) {
      const byId = stored.get(entry.id);
      if (byId && byId.field !== field)
        throw new Error(
          t("导入记录的 ID 与其他类型的已有配置冲突，请先修改源配置。"),
        );
      const matches =
        field === "hosts" ? (hosts.get(destination(entry as Host)) ?? []) : [];
      if (!byId && matches.length > 1) {
        throw new Error(
          t("导入主机匹配多条已有配置，请先处理重复主机后重新导入。"),
        );
      }
      const existing = byId ? byId.entry : matches[0];
      if (!existing) continue;
      if (matched.has(existing.id))
        throw new Error(
          t("多条导入记录匹配同一已有配置，请先处理重复记录后重新导入。"),
        );
      matched.add(existing.id);
      targets.set(entry.id, existing);
      if (!equal(existing, entry))
        conflicts.push({
          key: choiceKey(field, entry.id),
          field,
          existing,
          incoming: entry,
        });
    }
  }
  const groups = new Map(
    (current.groups ?? []).map((group) => [group.name, group]),
  );
  for (const group of incoming.groups ?? []) {
    const existing = groups.get(group.name);
    if (existing && !equal(existing, group))
      conflicts.push({
        key: choiceKey("groups", group.name),
        field: "groups",
        existing,
        incoming: group,
      });
  }
  return { current, incoming, targets, conflicts };
}

function mapRoot(
  root: SavedWorkspaceNode,
  hostIds: ReadonlyMap<string, string>,
): SavedWorkspaceNode {
  if (root.type === "leaf") {
    if (root.kind === "local" || root.kind === "serial") return root;
    const profileId = hostIds.get(root.profileId);
    return profileId !== undefined && profileId !== root.profileId
      ? { ...root, profileId }
      : root;
  }
  const first = mapRoot(root.first, hostIds);
  const second = mapRoot(root.second, hostIds);
  return first === root.first && second === root.second
    ? root
    : { ...root, first, second };
}

export function mergeWorkspaceImport(
  plan: WorkspaceImportPlan,
  choices: ReadonlyMap<string, ImportChoice>,
  t: Translator = (key) => key,
): Workspace {
  for (const conflict of plan.conflicts) {
    if (!choices.has(conflict.key))
      throw new Error(t("请逐项选择保留已有配置或使用导入配置。"));
  }
  const { current, incoming, targets } = plan;
  const existingHostIds = new Map<string, string>();
  const incomingHostIds = new Map<string, string>();
  for (const host of incoming.hosts) {
    const existing = targets.get(host.id);
    const selected =
      existing && choices.get(choiceKey("hosts", host.id)) === "existing"
        ? existing.id
        : host.id;
    incomingHostIds.set(host.id, selected);
    if (existing) existingHostIds.set(existing.id, selected);
  }
  const imported = new Set<Entry>();
  const next = { ...current };
  for (const field of fields) {
    if (current[field] === undefined && incoming[field] === undefined) continue;
    const replacements = new Map<string, Entry>();
    const additions: Entry[] = [];
    for (const entry of incoming[field] ?? []) {
      const existing = targets.get(entry.id);
      if (
        existing &&
        (equal(existing, entry) ||
          choices.get(choiceKey(field, entry.id)) === "existing")
      )
        continue;
      imported.add(entry);
      if (existing) replacements.set(existing.id, entry);
      else additions.push(entry);
    }
    Object.assign(next, {
      [field]: [
        ...(current[field] ?? []).map(
          (entry) => replacements.get(entry.id) ?? entry,
        ),
        ...additions,
      ],
    });
  }
  if (current.groups !== undefined || incoming.groups !== undefined) {
    const groups = new Map(
      (current.groups ?? []).map((group) => [group.name, group]),
    );
    for (const group of incoming.groups ?? []) {
      if (
        !groups.has(group.name) ||
        choices.get(choiceKey("groups", group.name)) === "incoming"
      )
        groups.set(group.name, group);
    }
    next.groups = [...groups.values()];
  }
  // Keep associations attached to the host chosen by the user on either side.
  next.snippets = next.snippets.map((snippet) => {
    if (snippet.hostIds === undefined) return snippet;
    const ids = imported.has(snippet) ? incomingHostIds : existingHostIds;
    if (!snippet.hostIds.some((id) => ids.has(id) && ids.get(id) !== id))
      return snippet;
    return {
      ...snippet,
      hostIds: [...new Set(snippet.hostIds.map((id) => ids.get(id) ?? id))],
    };
  });
  next.tunnels = next.tunnels.map((tunnel) => {
    const ids = imported.has(tunnel) ? incomingHostIds : existingHostIds;
    const hostId = ids.get(tunnel.hostId);
    return hostId !== undefined && hostId !== tunnel.hostId
      ? { ...tunnel, hostId }
      : tunnel;
  });
  if (next.savedWorkspaces !== undefined) {
    next.savedWorkspaces = next.savedWorkspaces.map((saved) => {
      const root = mapRoot(
        saved.root,
        imported.has(saved) ? incomingHostIds : existingHostIds,
      );
      return root === saved.root ? saved : { ...saved, root };
    });
  }
  if (next.healthScans !== undefined) {
    next.healthScans = next.healthScans.map((task) => {
      const ids = imported.has(task) ? incomingHostIds : existingHostIds;
      if (!task.hostIds.some((id) => ids.has(id) && ids.get(id) !== id))
        return task;
      return {
        ...task,
        hostIds: [...new Set(task.hostIds.map((id) => ids.get(id) ?? id))],
        overrides: task.overrides.map((item) => {
          const hostId = ids.get(item.hostId);
          return hostId !== undefined && hostId !== item.hostId
            ? { ...item, hostId }
            : item;
        }),
      };
    });
  }
  return next;
}
