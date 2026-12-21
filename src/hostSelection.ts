import { hostGroupNames } from "./hostGroups.ts";
import type { Workspace } from "./types";

type TranslateSelectionError = (
  message: "所选连接已变化，请重新选择。" | "目标分组已不存在，请重新选择。",
) => string;

export function selectHostIds(
  entries: readonly { id: string }[],
  selected: ReadonlySet<string>,
  id: string,
  anchor: string | null,
  shift: boolean,
  additive: boolean,
): Set<string> {
  const visible = new Set(entries.map((entry) => entry.id));
  const current = new Set([...selected].filter((value) => visible.has(value)));
  const to = entries.findIndex((entry) => entry.id === id);
  if (to === -1) return current;
  if (shift && anchor !== null) {
    const from = entries.findIndex((entry) => entry.id === anchor);
    if (from !== -1) {
      const next = additive ? current : new Set<string>();
      for (let index = Math.min(from, to); index <= Math.max(from, to); index++)
        next.add(entries[index].id);
      return next;
    }
  }
  if (!additive) return new Set([id]);
  if (current.has(id)) current.delete(id);
  else current.add(id);
  return current;
}

export function selectedConnections(
  workspace: Workspace,
  ids: readonly string[],
  t: TranslateSelectionError = (message) => message,
) {
  const selected = new Set(ids);
  const available = new Map(
    [
      ...workspace.hosts,
      ...(workspace.localTerminals ?? []),
      ...(workspace.serialConnections ?? []),
      ...(workspace.savedWorkspaces ?? []),
    ].map((profile) => [profile.id, profile] as const),
  );
  if (
    selected.size === 0 ||
    selected.size !== ids.length ||
    ids.some((id) => !available.has(id))
  )
    throw new Error(t("所选连接已变化，请重新选择。"));
  return ids.map((id) => available.get(id)!);
}

export function moveConnectionsToGroup(
  workspace: Workspace,
  ids: readonly string[],
  group: string,
  t: TranslateSelectionError = (message) => message,
): Workspace {
  const selected = new Set(
    selectedConnections(workspace, ids, t).map((profile) => profile.id),
  );
  if (!hostGroupNames(workspace).includes(group))
    throw new Error(t("目标分组已不存在，请重新选择。"));
  function move<T extends { id: string; group: string }>(profiles: T[]): T[] {
    if (
      !profiles.some(
        (profile) => selected.has(profile.id) && profile.group !== group,
      )
    )
      return profiles;
    return profiles.map((profile) =>
      selected.has(profile.id) && profile.group !== group
        ? { ...profile, group }
        : profile,
    );
  }
  const hosts = move(workspace.hosts);
  const localTerminals =
    workspace.localTerminals === undefined
      ? undefined
      : move(workspace.localTerminals);
  const serialConnections =
    workspace.serialConnections === undefined
      ? undefined
      : move(workspace.serialConnections);
  const savedWorkspaces =
    workspace.savedWorkspaces === undefined
      ? undefined
      : move(workspace.savedWorkspaces);
  if (
    hosts === workspace.hosts &&
    localTerminals === workspace.localTerminals &&
    serialConnections === workspace.serialConnections &&
    savedWorkspaces === workspace.savedWorkspaces
  )
    return workspace;
  return {
    ...workspace,
    hosts,
    ...(localTerminals === undefined ? {} : { localTerminals }),
    ...(serialConnections === undefined ? {} : { serialConnections }),
    ...(savedWorkspaces === undefined ? {} : { savedWorkspaces }),
  };
}

export function removeConnections(
  workspace: Workspace,
  ids: readonly string[],
  t: TranslateSelectionError = (message) => message,
): Workspace {
  const selected = new Set(
    selectedConnections(workspace, ids, t).map((profile) => profile.id),
  );
  const removedHosts = new Set(
    workspace.hosts
      .filter((host) => selected.has(host.id))
      .map((host) => host.id),
  );
  function remove<T extends { id: string }>(profiles: T[]): T[] {
    return profiles.some((profile) => selected.has(profile.id))
      ? profiles.filter((profile) => !selected.has(profile.id))
      : profiles;
  }
  return {
    ...workspace,
    hosts: remove(workspace.hosts),
    tunnels: workspace.tunnels.some((tunnel) => removedHosts.has(tunnel.hostId))
      ? workspace.tunnels.filter((tunnel) => !removedHosts.has(tunnel.hostId))
      : workspace.tunnels,
    ...(workspace.localTerminals === undefined
      ? {}
      : { localTerminals: remove(workspace.localTerminals) }),
    ...(workspace.serialConnections === undefined
      ? {}
      : { serialConnections: remove(workspace.serialConnections) }),
    ...(workspace.savedWorkspaces === undefined
      ? {}
      : { savedWorkspaces: remove(workspace.savedWorkspaces) }),
  };
}
