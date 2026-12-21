import type { MessageKey, TranslationValues } from "./i18n";
import type { SessionRequest } from "./components/TerminalPane";
import type { PaneNode, SessionGroup } from "./sessionLayout";
import type { Session } from "./sessionTypes";
import type { SavedWorkspace, SavedWorkspaceNode, Workspace } from "./types";

export function savedWorkspaceLeaves(
  root: SavedWorkspaceNode,
): Extract<SavedWorkspaceNode, { type: "leaf" }>[] {
  const leaves: Extract<SavedWorkspaceNode, { type: "leaf" }>[] = [];
  function visit(node: SavedWorkspaceNode) {
    if (node.type === "leaf") leaves.push(node);
    else {
      visit(node.first);
      visit(node.second);
    }
  }
  visit(root);
  return leaves;
}

export function createSavedWorkspaceRoot(
  group: SessionGroup,
  sessions: readonly Session[],
  profileIds: ReadonlyMap<string, string>,
  directoryRevision: number,
  t: (key: MessageKey, values?: TranslationValues) => string,
): Pick<SavedWorkspace, "root" | "focusedIndex"> {
  const source = new Map(sessions.map((session) => [session.key, session]));
  const keys = new Set<string>();
  let focusedIndex = -1;
  function visit(node: PaneNode, depth: number): SavedWorkspaceNode {
    if (depth > 16) throw new Error(t("分屏层级不能超过 16 层。"));
    if (node.type === "split") {
      if (
        (node.direction !== "row" && node.direction !== "column") ||
        !Number.isFinite(node.ratio) ||
        node.ratio < 0.15 ||
        node.ratio > 0.85
      )
        throw new Error(t("分屏方向或比例无效。"));
      return {
        type: "split",
        direction: node.direction,
        ratio: node.ratio,
        first: visit(node.first, depth + 1),
        second: visit(node.second, depth + 1),
      };
    }
    const session = source.get(node.sessionKey);
    if (session === undefined) throw new Error(t("这个会话已关闭。"));
    if (session.directoryRevision !== directoryRevision)
      throw new Error(t("工作区包含其他数据目录的会话。"));
    if (keys.has(session.key)) throw new Error(t("工作区包含重复的会话。"));
    const kind = session.request.kind;
    if (kind === "scp" || kind === "tunnel")
      throw new Error(t("传输任务和端口转发不能保存为分屏工作区。"));
    const profileId = profileIds.get(session.key);
    if (profileId === undefined || profileId === "")
      throw new Error(t("工作区中的连接尚未保存。"));
    if (session.key === group.focusedKey) focusedIndex = keys.size;
    keys.add(session.key);
    if (keys.size > 32) throw new Error(t("工作区最多包含 32 个面板。"));
    return { type: "leaf", kind, profileId, title: session.title };
  }
  const root = visit(group.root, 0);
  if (keys.size < 2) throw new Error(t("分屏工作区至少需要两个面板。"));
  if (focusedIndex === -1) throw new Error(t("焦点会话不在会话组中。"));
  return { root, focusedIndex };
}

export function restoreSavedWorkspace(
  profile: SavedWorkspace,
  workspace: Workspace,
  directoryRevision: number,
  t: (key: MessageKey, values?: TranslationValues) => string,
  expectedDirectory?: string,
): { group: SessionGroup; sessions: Session[] } {
  const resolved: { title: string; request: SessionRequest }[] = [];
  function preflight(node: SavedWorkspaceNode, depth: number) {
    if (depth > 16) throw new Error(t("分屏层级不能超过 16 层。"));
    if (node.type === "split") {
      if (
        (node.direction !== "row" && node.direction !== "column") ||
        !Number.isFinite(node.ratio) ||
        node.ratio < 0.15 ||
        node.ratio > 0.85
      )
        throw new Error(t("分屏方向或比例无效。"));
      preflight(node.first, depth + 1);
      preflight(node.second, depth + 1);
      return;
    }
    let request: SessionRequest;
    switch (node.kind) {
      case "ssh":
      case "telnet":
      case "vnc":
      case "sftp": {
        const host = workspace.hosts.find((item) => item.id === node.profileId);
        const protocol = node.kind === "sftp" ? "ssh" : node.kind;
        if (host === undefined || (host.protocol ?? "ssh") !== protocol)
          throw new Error(
            t("工作区中的连接已被删除：{name}", { name: node.title }),
          );
        request = { kind: node.kind, host };
        break;
      }
      case "local": {
        const local = (workspace.localTerminals ?? []).find(
          (item) => item.id === node.profileId,
        );
        if (local === undefined)
          throw new Error(
            t("工作区中的连接已被删除：{name}", { name: node.title }),
          );
        request = { kind: "local", profile: local };
        break;
      }
      case "serial": {
        const serial = (workspace.serialConnections ?? []).find(
          (item) => item.id === node.profileId,
        );
        if (serial === undefined)
          throw new Error(
            t("工作区中的连接已被删除：{name}", { name: node.title }),
          );
        request = { kind: "serial", profile: serial };
        break;
      }
    }
    resolved.push({ title: node.title, request });
    if (resolved.length > 32) throw new Error(t("工作区最多包含 32 个面板。"));
  }
  preflight(profile.root, 0);
  if (resolved.length < 2) throw new Error(t("分屏工作区至少需要两个面板。"));
  if (
    !Number.isInteger(profile.focusedIndex) ||
    profile.focusedIndex < 0 ||
    profile.focusedIndex >= resolved.length
  )
    throw new Error(t("焦点会话不在会话组中。"));

  const sessions: Session[] = resolved.map(({ title, request }) => ({
    key: crypto.randomUUID(),
    title,
    request,
    directoryRevision,
    expectedDirectory,
    history: [],
    historySupported: false,
    status: "starting",
  }));
  let index = 0;
  function restore(node: SavedWorkspaceNode): PaneNode {
    if (node.type === "leaf")
      return { type: "leaf", sessionKey: sessions[index++].key };
    return {
      type: "split",
      id: crypto.randomUUID(),
      direction: node.direction,
      ratio: node.ratio,
      first: restore(node.first),
      second: restore(node.second),
    };
  }
  return {
    group: {
      id: crypto.randomUUID(),
      root: restore(profile.root),
      focusedKey: sessions[profile.focusedIndex].key,
    },
    sessions,
  };
}
