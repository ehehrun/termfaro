import { translate, type MessageKey, type TranslationValues } from "./i18n.ts";
import assert from "node:assert/strict";
import test from "node:test";
import {
  createSavedWorkspaceRoot,
  restoreSavedWorkspace,
  savedWorkspaceLeaves,
} from "./savedWorkspace.ts";
import {
  collectSessionKeys,
  initialSessionLayout,
  sessionLayoutReducer,
  type SessionGroup,
} from "./sessionLayout.ts";
import type { Session } from "./sessionTypes.ts";
import {
  emptyWorkspace,
  newHost,
  newLocalTerminal,
  newSerialConnection,
  type SavedWorkspace,
  type SavedWorkspaceNode,
} from "./types.ts";
import { hostGroupNames, putHostGroup, removeHostGroup } from "./hostGroups.ts";
import { sortedConnections } from "./connectionSort.ts";

const t = (key: MessageKey, values?: TranslationValues) =>
  translate("zh-CN", key, values);

function fixture() {
  const host = { ...newHost(), id: "host", username: "DOMAIN\\用户#-@" };
  const local = {
    ...newLocalTerminal(),
    id: "local",
    startupCommand: "echo saved\n",
  };
  const serial = { ...newSerialConnection(), id: "serial" };
  const workspace = {
    ...emptyWorkspace,
    hosts: [host],
    localTerminals: [local],
    serialConnections: [serial],
  };
  const request: Session["request"][] = [
    { kind: "ssh", host },
    { kind: "local", profile: local },
    { kind: "serial", profile: serial },
    { kind: "sftp", host },
    { kind: "ssh", host },
  ];
  const sessions: Session[] = request.map((request, index) => ({
    key: `session-${index}`,
    title: `  会话 #${index}  `,
    request,
    directoryRevision: 7,
    history: ["private history"],
    historySupported: true,
    theme: "nord",
    status: "running",
  }));
  let root: SessionGroup["root"] = {
    type: "leaf",
    sessionKey: sessions[0].key,
  };
  for (let index = 1; index < sessions.length; index++)
    root = {
      type: "split",
      id: `split-${index}`,
      direction: index % 2 === 0 ? "row" : "column",
      ratio: 0.2 + index * 0.1,
      first: root,
      second: { type: "leaf", sessionKey: sessions[index].key },
    };
  const group = { id: "original", root, focusedKey: sessions[2].key };
  const ids = new Map(
    sessions.map((session) => [
      session.key,
      session.request.kind === "local"
        ? local.id
        : session.request.kind === "serial"
          ? serial.id
          : host.id,
    ]),
  );
  const captured = createSavedWorkspaceRoot(group, sessions, ids, 7, t);
  const profile: SavedWorkspace = {
    id: "workspace",
    name: "工作区",
    group: "  原分组  ",
    favorite: true,
    createdAt: 100,
    lastUsedAt: 200,
    ...captured,
  };
  return { workspace, sessions, group, ids, profile };
}

test("保存和恢复完整嵌套分屏，保留顺序、比例、焦点和原始名称", () => {
  const { workspace, sessions, group, profile } = fixture();
  const before = JSON.stringify({ workspace, sessions, group, profile });
  const restored = restoreSavedWorkspace(profile, workspace, 11, t);
  assert.deepEqual(
    restored.sessions.map((session) => session.title),
    sessions.map((session) => session.title),
  );
  assert.deepEqual(
    restored.sessions.map((session) => session.request.kind),
    ["ssh", "local", "serial", "sftp", "ssh"],
  );
  assert.equal(restored.group.focusedKey, restored.sessions[2].key);
  assert.deepEqual(
    collectSessionKeys(restored.group.root),
    restored.sessions.map((session) => session.key),
  );
  const recaptured = createSavedWorkspaceRoot(
    restored.group,
    restored.sessions,
    new Map(
      restored.sessions.map((session, index) => [
        session.key,
        savedWorkspaceLeaves(profile.root)[index].profileId,
      ]),
    ),
    11,
    t,
  );
  assert.deepEqual(recaptured, {
    root: profile.root,
    focusedIndex: profile.focusedIndex,
  });
  assert.equal(JSON.stringify({ workspace, sessions, group, profile }), before);
  for (const session of restored.sessions) {
    assert.equal(session.directoryRevision, 11);
    assert.equal(session.status, "starting");
    assert.deepEqual(session.history, []);
    assert.equal(session.historySupported, false);
    assert.equal("theme" in session, false);
    assert.equal("exitCode" in session, false);
  }
  const serialized = JSON.stringify(profile);
  for (const excluded of [
    "session-",
    "split-",
    "private history",
    "nord",
    "username",
    "startupCommand",
    "directoryRevision",
    "status",
  ])
    assert.equal(serialized.includes(excluded), false, excluded);
});

test("每次打开生成独立运行时标识，并直接引用当前配置而非保存时的旧快照", () => {
  const { workspace, profile } = fixture();
  const changedHost = {
    ...workspace.hosts[0],
    hostname: "new.example",
    credentialId: "latest-credential",
  };
  const current = { ...workspace, hosts: [changedHost] };
  const first = restoreSavedWorkspace(profile, current, 7, t);
  const second = restoreSavedWorkspace(profile, current, 7, t);
  assert.notEqual(first.group.id, second.group.id);
  const allKeys = [...first.sessions, ...second.sessions].map(
    (session) => session.key,
  );
  assert.equal(new Set(allKeys).size, 10);
  for (const session of first.sessions)
    if (session.request.kind === "ssh" || session.request.kind === "sftp")
      assert.strictEqual(session.request.host, changedHost);
  const state = sessionLayoutReducer(initialSessionLayout, {
    type: "addGroup",
    group: first.group,
  });
  const both = sessionLayoutReducer(state, {
    type: "addGroup",
    group: second.group,
  });
  assert.equal(both.groups.length, 2);
  assert.strictEqual(both.groups[0].root, first.group.root);
});

test("缺失配置和错误类型引用在创建任何运行时组之前失败，不跳过面板", () => {
  const { workspace, profile } = fixture();
  for (const changed of [
    { ...workspace, hosts: [] },
    { ...workspace, localTerminals: [] },
    { ...workspace, serialConnections: [] },
  ])
    assert.throws(
      () => restoreSavedWorkspace(profile, changed, 7, t),
      /连接已被删除/,
    );
  const wrongType: SavedWorkspace = {
    ...profile,
    root: {
      type: "split",
      direction: "row",
      ratio: 0.5,
      first: {
        type: "leaf",
        kind: "ssh",
        profileId: "local",
        title: "错误引用",
      },
      second: {
        type: "leaf",
        kind: "local",
        profileId: "local",
        title: "本地",
      },
    },
  };
  assert.throws(
    () => restoreSavedWorkspace(wrongType, workspace, 7, t),
    /错误引用/,
  );
});

test("Telnet 和 VNC 会话保留协议和焦点，打开时校验当前主机的协议", () => {
  const { sessions, profile } = fixture();
  const telnet = { ...newHost(), id: "telnet", protocol: "telnet" } as const;
  const vnc = { ...newHost(), id: "vnc", protocol: "vnc" } as const;
  const terminals: Session[] = [
    { ...sessions[0], request: { kind: "telnet", host: telnet } },
    { ...sessions[1], request: { kind: "vnc", host: vnc } },
  ];
  const group: SessionGroup = {
    id: "network-group",
    focusedKey: terminals[1].key,
    root: {
      type: "split",
      id: "network-split",
      direction: "column",
      ratio: 0.6,
      first: { type: "leaf", sessionKey: terminals[0].key },
      second: { type: "leaf", sessionKey: terminals[1].key },
    },
  };
  const saved = {
    ...profile,
    ...createSavedWorkspaceRoot(
      group, terminals,
      new Map([[terminals[0].key, telnet.id], [terminals[1].key, vnc.id]]),
      7, t,
    ),
  };
  assert.deepEqual(savedWorkspaceLeaves(saved.root), [
    { type: "leaf", kind: "telnet", profileId: telnet.id, title: terminals[0].title },
    { type: "leaf", kind: "vnc", profileId: vnc.id, title: terminals[1].title },
  ]);
  const current = { ...emptyWorkspace, hosts: [telnet, vnc] };
  const restored = restoreSavedWorkspace(saved, current, 9, t, "/current");
  assert.deepEqual(restored.sessions.map((session) => session.request), [
    { kind: "telnet", host: telnet }, { kind: "vnc", host: vnc },
  ]);
  assert.equal(restored.group.focusedKey, restored.sessions[1].key);
  assert.equal(restored.group.root.type === "split" && restored.group.root.ratio, 0.6);
  assert.deepEqual(restored.sessions.map((session) => session.expectedDirectory), ["/current", "/current"]);
  assert.throws(
    () => restoreSavedWorkspace(saved, { ...current, hosts: [telnet, { ...vnc, protocol: "ssh" }] }, 9, t),
    /连接已被删除/,
  );
});

test("保存拒绝跨目录、关闭、重复、未保存、不可重放任务及无效焦点", () => {
  const { sessions, group, ids } = fixture();
  assert.throws(
    () => createSavedWorkspaceRoot(group, sessions, ids, 8, t),
    /其他数据目录/,
  );
  assert.throws(
    () => createSavedWorkspaceRoot(group, sessions.slice(1), ids, 7, t),
    /已关闭/,
  );
  assert.throws(
    () => createSavedWorkspaceRoot(group, sessions, new Map(), 7, t),
    /尚未保存/,
  );
  assert.throws(
    () =>
      createSavedWorkspaceRoot(
        { ...group, focusedKey: "absent" },
        sessions,
        ids,
        7,
        t,
      ),
    /焦点/,
  );
  const duplicate: SessionGroup = {
    ...group,
    root: {
      type: "split",
      id: "duplicate",
      direction: "row",
      ratio: 0.5,
      first: { type: "leaf", sessionKey: sessions[0].key },
      second: { type: "leaf", sessionKey: sessions[0].key },
    },
  };
  assert.throws(
    () => createSavedWorkspaceRoot(duplicate, sessions, ids, 7, t),
    /重复/,
  );
  const host = newHost();
  const requests: Session["request"][] = [
    {
      kind: "scp",
      host,
      localPath: "/a",
      remotePath: "/b",
      direction: "upload",
      recursive: false,
    },
    {
      kind: "tunnel",
      host,
      tunnel: {
        id: "tunnel",
        name: "Forward",
        hostId: host.id,
        kind: "local",
        listenPort: 1,
        destinationHost: "localhost",
        destinationPort: 2,
      },
    },
  ];
  for (const request of requests)
    assert.throws(
      () =>
        createSavedWorkspaceRoot(
          group,
          [{ ...sessions[0], request }, ...sessions.slice(1)],
          ids,
          7,
          t,
        ),
      /不能保存/,
    );
});

test("持久分屏边界拒绝坏比例、越界焦点、过深和过多叶子", () => {
  const { workspace, profile } = fixture();
  if (profile.root.type !== "split") throw new Error("Expected split");
  const root = profile.root;
  for (const ratio of [NaN, Infinity, -1, 0.14, 0.86])
    assert.throws(
      () =>
        restoreSavedWorkspace(
          { ...profile, root: { ...root, ratio } },
          workspace,
          7,
          t,
        ),
      /比例/,
    );
  for (const focusedIndex of [-1, 5, 0.5, NaN])
    assert.throws(
      () =>
        restoreSavedWorkspace({ ...profile, focusedIndex }, workspace, 7, t),
      /焦点/,
    );
  const leaf = savedWorkspaceLeaves(profile.root)[0];
  assert.throws(
    () => restoreSavedWorkspace({ ...profile, root: leaf }, workspace, 7, t),
    /至少需要/,
  );
  let deep: SavedWorkspaceNode = leaf;
  for (let index = 0; index < 17; index++)
    deep = {
      type: "split",
      direction: "row",
      ratio: 0.5,
      first: leaf,
      second: deep,
    };
  assert.throws(
    () => restoreSavedWorkspace({ ...profile, root: deep }, workspace, 7, t),
    /16 层/,
  );
  function balanced(count: number): SavedWorkspaceNode {
    if (count === 1) return leaf;
    const half = Math.floor(count / 2);
    return {
      type: "split",
      direction: "column",
      ratio: 0.5,
      first: balanced(half),
      second: balanced(count - half),
    };
  }
  assert.equal(
    restoreSavedWorkspace({ ...profile, root: balanced(32) }, workspace, 7, t)
      .sessions.length,
    32,
  );
  assert.throws(
    () =>
      restoreSavedWorkspace(
        { ...profile, root: balanced(33) },
        workspace,
        7,
        t,
      ),
    /32 个/,
  );
});

test("addGroup 一次添加完整树，拒绝组、会话、分隔条冲突和无效焦点", () => {
  const { workspace, profile } = fixture();
  const { group } = restoreSavedWorkspace(profile, workspace, 7, t);
  const state = sessionLayoutReducer(initialSessionLayout, {
    type: "addGroup",
    group,
  });
  const before = JSON.stringify(state);
  assert.throws(
    () => sessionLayoutReducer(state, { type: "addGroup", group }),
    /已存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "addGroup",
        group: { ...group, id: "fresh" },
      }),
    /已存在/,
  );
  const fresh = restoreSavedWorkspace(profile, workspace, 7, t).group;
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "addGroup",
        group: { ...fresh, focusedKey: "absent" },
      }),
    /焦点/,
  );
  if (group.root.type !== "split" || fresh.root.type !== "split")
    throw new Error("Expected split");
  const originalRoot = group.root;
  const freshRoot = fresh.root;
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "addGroup",
        group: { ...fresh, root: { ...freshRoot, id: originalRoot.id } },
      }),
    /已存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "addGroup",
        group: { ...fresh, root: { ...freshRoot, ratio: NaN } },
      }),
    /比例/,
  );
  assert.equal(JSON.stringify(state), before);
});

test("工作区参与分组、收藏元数据与现有时间排序，保留布局对象和旧数据缺省", () => {
  const { workspace, profile } = fixture();
  const current = { ...workspace, savedWorkspaces: [profile] };
  assert.deepEqual(hostGroupNames(current), [profile.group]);
  const renamed = putHostGroup(
    current,
    { name: "新分组", icon: "folder" },
    profile.group,
  );
  assert.equal(renamed.savedWorkspaces![0].group, "新分组");
  assert.strictEqual(renamed.savedWorkspaces![0].root, profile.root);
  const removed = removeHostGroup(renamed, "新分组");
  assert.equal(removed.savedWorkspaces![0].group, "");
  assert.equal(removed.savedWorkspaces![0].favorite, true);
  assert.deepEqual(
    sortedConnections([{ ...newHost(), createdAt: 50 }, profile], "createdAt").map(
      (item) => item.createdAt,
    ),
    [100, 50],
  );
  assert.equal("savedWorkspaces" in removeHostGroup(workspace, "none"), false);
});
