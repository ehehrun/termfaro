import type { SessionRequest } from "./components/TerminalPane";
import {
  collectSessionKeys,
  sessionLayoutReducer,
  type PaneNode,
  type SessionGroup,
  type SessionLayoutState,
} from "./sessionLayout.ts";
import type { Session } from "./sessionTypes";

type RestorableRequest = Extract<
  SessionRequest,
  { kind: "ssh" | "telnet" | "vnc" | "local" | "serial" }
>;

export interface SessionRestore {
  groups: SessionGroup[];
  sessions: { key: string; title: string; request: RestorableRequest }[];
}

export interface StoredSessionRestore {
  directory: string;
  snapshot: SessionRestore | null;
}

export function snapshotSessionTabs(
  layout: SessionLayoutState,
  sessions: readonly Session[],
  revisions: ReadonlySet<number>,
  attachingKeys?: ReadonlyMap<string, unknown>,
): SessionRestore | null {
  const restorable: SessionRestore["sessions"] = [];
  const excluded: string[] = [];
  for (const session of sessions) {
    const { key, title, request, directoryRevision } = session;
    if (
      revisions.has(directoryRevision) &&
      !attachingKeys?.has(key) &&
      (request.kind === "ssh" ||
        request.kind === "telnet" ||
        request.kind === "vnc" ||
        request.kind === "local" ||
        request.kind === "serial")
    )
      restorable.push({ key, title, request });
    else excluded.push(key);
  }
  if (restorable.length === 0) return null;
  const { groups } = sessionLayoutReducer(layout, {
    type: "closeSessions",
    keys: excluded,
  });
  return { groups, sessions: restorable };
}

export function restoreSessionTabs(
  snapshot: SessionRestore,
  current: SessionLayoutState,
  directoryRevision: number,
  directory: string,
): { layout: SessionLayoutState; sessions: Session[] } {
  const existing = new Set(
    current.groups.flatMap(({ root }) => collectSessionKeys(root)),
  );
  const { groups } = sessionLayoutReducer(
    { groups: snapshot.groups, activeGroupId: null },
    {
      type: "closeSessions",
      keys: snapshot.sessions
        .filter(({ key }) => existing.has(key))
        .map(({ key }) => key),
    },
  );
  // Live sessions can survive a directory switch. Keep their keys and layout.
  function rekeySplits(node: PaneNode): PaneNode {
    if (node.type === "leaf") return node;
    return {
      ...node,
      id: crypto.randomUUID(),
      first: rekeySplits(node.first),
      second: rekeySplits(node.second),
    };
  }
  const appended =
    current.groups.length === 0
      ? groups
      : groups.map((group) => ({
          ...group,
          id: crypto.randomUUID(),
          root: rekeySplits(group.root),
        }));
  return {
    layout: { ...current, groups: [...current.groups, ...appended] },
    sessions: snapshot.sessions
      .filter(({ key }) => !existing.has(key))
      .map((session) => ({
        ...session,
        directoryRevision,
        expectedDirectory: directory,
        status: "idle",
        history: [],
        historySupported: false,
      })),
  };
}
