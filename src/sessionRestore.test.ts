import assert from "node:assert/strict";
import test from "node:test";
import {
  initialSessionLayout,
  type SessionLayoutState,
} from "./sessionLayout.ts";
import {
  restoreSessionTabs,
  snapshotSessionTabs,
} from "./sessionRestore.ts";
import type { Session } from "./sessionTypes";
import { newHost } from "./types.ts";

const host = { ...newHost(), hostname: "example.test" };
const leaf = (sessionKey: string) => ({ type: "leaf" as const, sessionKey });
const layout: SessionLayoutState = {
  groups: [
    {
      id: "split-group",
      focusedKey: "transfer",
      root: {
        type: "split",
        id: "divider",
        direction: "row",
        ratio: 0.65,
        first: leaf("ssh"),
        second: {
          type: "split",
          id: "transfer-divider",
          direction: "column",
          ratio: 0.3,
          first: leaf("transfer"),
          second: leaf("local"),
        },
      },
    },
    { id: "other-group", focusedKey: "other", root: leaf("other") },
  ],
  activeGroupId: "split-group",
};

function session(
  key: string,
  request: Session["request"],
  directoryRevision = 1,
): Session {
  return {
    key,
    title: key + " renamed",
    request,
    directoryRevision,
    history: ["private history"],
    historySupported: true,
    locked: { pin: true, biometrics: false },
    theme: "graphite-dark",
    status: "exited",
    exitCode: 255,
  };
}

test("session snapshot retains restorable layout without runtime or other-directory state", () => {
  const snapshot = snapshotSessionTabs(
    layout,
    [
      session("ssh", { kind: "ssh", host }),
      session("transfer", {
        kind: "scp",
        host,
        localPath: "/private",
        remotePath: "/upload",
        direction: "upload",
        recursive: false,
      }),
      session("local", { kind: "local" }),
      session("other", { kind: "ssh", host }, 2),
    ],
    new Set([1]),
  );
  assert.deepEqual(snapshot, {
    groups: [
      {
        id: "split-group",
        focusedKey: "local",
        root: {
          type: "split",
          id: "divider",
          direction: "row",
          ratio: 0.65,
          first: leaf("ssh"),
          second: leaf("local"),
        },
      },
    ],
    sessions: [
      { key: "ssh", title: "ssh renamed", request: { kind: "ssh", host } },
      { key: "local", title: "local renamed", request: { kind: "local" } },
    ],
  });
  assert.ok(snapshot);
  const restored = restoreSessionTabs(snapshot, initialSessionLayout, 3, "/data");
  assert.deepEqual(restored.layout, { groups: snapshot.groups, activeGroupId: null });
  assert.deepEqual(
    restored.sessions.map(({ status, directoryRevision, expectedDirectory, history }) =>
      [status, directoryRevision, expectedDirectory, history],
    ),
    [["idle", 3, "/data", []], ["idle", 3, "/data", []]],
  );
});

test("restoring into an existing workspace keeps live tabs and only appends missing ones", () => {
  const current: SessionLayoutState = {
    activeGroupId: "split-group",
    groups: [
      { id: "split-group", focusedKey: "ssh", root: leaf("ssh") },
      { id: "unrelated-group", focusedKey: "unrelated", root: leaf("unrelated") },
    ],
  };
  const restored = restoreSessionTabs(
    {
      groups: [
        {
          id: "split-group",
          focusedKey: "ssh",
          root: {
            type: "split",
            id: "old-divider",
            direction: "column",
            ratio: 0.5,
            first: leaf("ssh"),
            second: leaf("local"),
          },
        },
      ],
      sessions: [
        { key: "ssh", title: "SSH", request: { kind: "ssh", host } },
        { key: "local", title: "Local", request: { kind: "local" } },
      ],
    },
    current,
    2,
    "/data",
  );
  assert.equal(restored.layout.activeGroupId, current.activeGroupId);
  assert.deepEqual(restored.layout.groups.slice(0, 2), current.groups);
  assert.notEqual(restored.layout.groups[2].id, "split-group");
  assert.deepEqual(restored.layout.groups[2].root, leaf("local"));
  assert.deepEqual(restored.sessions.map(({ key }) => key), ["local"]);
});
