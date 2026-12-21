import type { HostGroup, Workspace } from "./types";

export function hostGroupNames(workspace: Workspace): string[] {
  return [
    ...new Set([
      ...(workspace.groups ?? []).map((group) => group.name),
      ...workspace.hosts.map((host) => host.group),
      ...(workspace.localTerminals ?? []).map((profile) => profile.group),
      ...(workspace.serialConnections ?? []).map((profile) => profile.group),
      ...(workspace.savedWorkspaces ?? []).map((profile) => profile.group),
    ]),
  ]
    .filter((name) => name !== "")
    .sort();
}

export function putHostGroup(
  workspace: Workspace,
  group: HostGroup,
  originalName: string | null,
): Workspace {
  const stored = workspace.groups ?? [];
  const replacing = stored.some((item) => item.name === originalName);
  const renamed = originalName !== null && originalName !== group.name;
  return {
    ...workspace,
    groups: replacing
      ? stored.map((item) => (item.name === originalName ? group : item))
      : [...stored, group],
    hosts: renamed
      ? workspace.hosts.map((host) =>
          host.group === originalName ? { ...host, group: group.name } : host,
        )
      : workspace.hosts,
    ...(renamed && workspace.localTerminals !== undefined
      ? {
          localTerminals: workspace.localTerminals.map((profile) =>
            profile.group === originalName
              ? { ...profile, group: group.name }
              : profile,
          ),
        }
      : {}),
    ...(renamed && workspace.serialConnections !== undefined
      ? {
          serialConnections: workspace.serialConnections.map((profile) =>
            profile.group === originalName
              ? { ...profile, group: group.name }
              : profile,
          ),
        }
      : {}),
    ...(renamed && workspace.savedWorkspaces !== undefined
      ? {
          savedWorkspaces: workspace.savedWorkspaces.map((profile) =>
            profile.group === originalName
              ? { ...profile, group: group.name }
              : profile,
          ),
        }
      : {}),
  };
}

export function removeHostGroup(workspace: Workspace, name: string): Workspace {
  return {
    ...workspace,
    groups: (workspace.groups ?? []).filter((group) => group.name !== name),
    hosts: workspace.hosts.map((host) =>
      host.group === name ? { ...host, group: "" } : host,
    ),
    ...(workspace.localTerminals === undefined
      ? {}
      : {
          localTerminals: workspace.localTerminals.map((profile) =>
            profile.group === name ? { ...profile, group: "" } : profile,
          ),
        }),
    ...(workspace.serialConnections === undefined
      ? {}
      : {
          serialConnections: workspace.serialConnections.map((profile) =>
            profile.group === name ? { ...profile, group: "" } : profile,
          ),
        }),
    ...(workspace.savedWorkspaces === undefined
      ? {}
      : {
          savedWorkspaces: workspace.savedWorkspaces.map((profile) =>
            profile.group === name ? { ...profile, group: "" } : profile,
          ),
        }),
  };
}
