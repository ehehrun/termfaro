import assert from "node:assert/strict";
import test from "node:test";
import {
  moveConnectionsToGroup,
  removeConnections,
  selectedConnections,
  selectHostIds,
} from "./hostSelection.ts";
import {
  emptyWorkspace,
  newHost,
  newLocalTerminal,
  newSerialConnection,
  type SavedWorkspace,
  type Workspace,
} from "./types.ts";

const entries = ["z", "a", "c", "b"].map((id) => ({ id }));

function workspace(): Workspace {
  const root: SavedWorkspace["root"] = {
    type: "split",
    direction: "row",
    ratio: 0.37,
    first: { type: "leaf", kind: "ssh", profileId: "ssh", title: "SSH" },
    second: { type: "leaf", kind: "local", profileId: "local", title: "Shell" },
  };
  return {
    ...emptyWorkspace,
    hosts: [
      {
        ...newHost(),
        id: "ssh",
        name: "生产节点",
        hostname: "example.test",
        username: "user#domain",
        group: "来源",
        credentialId: "original-credential",
        identityFile: "/keys/original path",
        tags: ["keep", "原文"],
        favorite: true,
        theme: "nord",
        createdAt: 11,
        lastUsedAt: 29,
        jumpserver: { asset: "asset-name", username: "target#user" },
      },
      { ...newHost(), id: "other-ssh", name: "未选择", group: "其他" },
    ],
    localTerminals: [
      {
        ...newLocalTerminal(),
        id: "local",
        name: "本地",
        group: "来源",
        workingDirectory: "~/原始目录",
        startupCommand: "printf '原文'\n",
        theme: "dracula",
        favorite: true,
        createdAt: 12,
      },
    ],
    serialConnections: [
      {
        ...newSerialConnection(),
        id: "serial",
        name: "调试串口",
        group: "来源",
        port: "COM12",
        baudRate: 230400,
        charset: "shiftJis",
        favorite: true,
        lastUsedAt: 31,
      },
    ],
    savedWorkspaces: [
      {
        id: "split",
        name: "工作区",
        group: "来源",
        favorite: true,
        focusedIndex: 1,
        root,
        createdAt: 13,
      },
      {
        id: "retained-split",
        name: "保留的原始引用",
        group: "其他",
        favorite: false,
        focusedIndex: 0,
        root,
      },
    ],
    groups: [
      { name: "来源", icon: "folder" },
      { name: "  目标组  ", icon: "cloud", color: "#Ab00Ff" },
    ],
    snippets: [
      {
        id: "snippet",
        name: "原绑定",
        command: "pwd",
        group: "原分组",
        hostIds: ["ssh"],
      },
    ],
    tunnels: [
      {
        id: "tunnel",
        name: "关联SSH转发",
        hostId: "ssh",
        kind: "local",
        listenPort: 8000,
        destinationHost: "localhost",
        destinationPort: 80,
      },
      {
        id: "other-tunnel",
        name: "其他转发",
        hostId: "other-ssh",
        kind: "dynamic",
        listenPort: 1080,
        destinationHost: "",
        destinationPort: 0,
      },
    ],
  };
}

test("普通单选替换原选择，不改写显示顺序或原选择集合", () => {
  const selected = new Set(["z", "b"]);
  assert.deepEqual(
    selectHostIds(entries, selected, "c", "z", false, false),
    new Set(["c"]),
  );
  assert.deepEqual(selected, new Set(["z", "b"]));
  assert.deepEqual(
    entries.map((entry) => entry.id),
    ["z", "a", "c", "b"],
  );
});

test("Shift 正反范围使用实际显示顺序，失效锚点退为当前点击", () => {
  assert.deepEqual(
    selectHostIds(entries, new Set(["z"]), "b", "a", true, false),
    new Set(["a", "c", "b"]),
  );
  assert.deepEqual(
    selectHostIds(entries, new Set(["z"]), "a", "b", true, false),
    new Set(["a", "c", "b"]),
  );
  assert.deepEqual(
    selectHostIds(entries, new Set(["z"]), "c", "filtered-out", true, false),
    new Set(["c"]),
  );
});

test("追加点击切换单项，追加范围保留现有可见选择，隐藏ID不残留", () => {
  assert.deepEqual(
    selectHostIds(entries, new Set(["z", "hidden"]), "a", null, false, true),
    new Set(["z", "a"]),
  );
  assert.deepEqual(
    selectHostIds(entries, new Set(["z", "a"]), "a", "z", false, true),
    new Set(["z"]),
  );
  assert.deepEqual(
    selectHostIds(entries, new Set(["z", "hidden"]), "b", "c", true, true),
    new Set(["z", "c", "b"]),
  );
  assert.deepEqual(
    selectHostIds(
      entries,
      new Set(["z", "hidden"]),
      "removed",
      "z",
      false,
      false,
    ),
    new Set(["z"]),
  );
});

test("一次移动四种原始连接，仅改变所选记录的group并保留未选引用", () => {
  const original = workspace();
  const before = structuredClone(original);
  const moved = moveConnectionsToGroup(
    original,
    ["ssh", "local", "serial", "split"],
    "  目标组  ",
  );
  assert.deepEqual(moved.hosts[0], {
    ...original.hosts[0],
    group: "  目标组  ",
  });
  assert.deepEqual(moved.localTerminals![0], {
    ...original.localTerminals![0],
    group: "  目标组  ",
  });
  assert.deepEqual(moved.serialConnections![0], {
    ...original.serialConnections![0],
    group: "  目标组  ",
  });
  assert.deepEqual(moved.savedWorkspaces![0], {
    ...original.savedWorkspaces![0],
    group: "  目标组  ",
  });
  assert.equal(moved.hosts[1], original.hosts[1]);
  assert.equal(moved.savedWorkspaces![1], original.savedWorkspaces![1]);
  assert.equal(
    moved.savedWorkspaces![0].root,
    original.savedWorkspaces![0].root,
  );
  assert.equal(moved.groups, original.groups);
  assert.equal(moved.snippets, original.snippets);
  assert.equal(moved.tunnels, original.tunnels);
  assert.deepEqual(original, before);
});

test("批量动作取得当前原对象并保留选择顺序，不生成连接副本", () => {
  const original = workspace();
  const selected = selectedConnections(original, [
    "split",
    "ssh",
    "serial",
    "local",
  ]);
  assert.equal(selected[0], original.savedWorkspaces![0]);
  assert.equal(selected[1], original.hosts[0]);
  assert.equal(selected[2], original.serialConnections![0]);
  assert.equal(selected[3], original.localTerminals![0]);
  assert.throws(
    () => selectedConnections(original, ["ssh", "missing"]),
    /所选连接已变化/,
  );
});

test("同组移动是原对象无操作，其他集合与原字段不重建", () => {
  const original = workspace();
  assert.equal(
    moveConnectionsToGroup(
      original,
      ["ssh", "local", "serial", "split"],
      "来源",
    ),
    original,
  );
  const moved = moveConnectionsToGroup(original, ["ssh"], "其他");
  assert.equal(moved.localTerminals, original.localTerminals);
  assert.equal(moved.serialConnections, original.serialConnections);
  assert.equal(moved.savedWorkspaces, original.savedWorkspaces);
});

test("目标名称按原文匹配，缺失目标或错误选择使整次操作失败且零改动", () => {
  const original = workspace();
  const before = structuredClone(original);
  assert.throws(
    () => moveConnectionsToGroup(original, ["ssh", "local"], "目标组"),
    /目标分组已不存在/,
  );
  for (const ids of [[], ["ssh", "ssh"], ["ssh", "removed"]]) {
    assert.throws(
      () => moveConnectionsToGroup(original, ids, "来源"),
      /所选连接已变化/,
    );
    assert.throws(() => removeConnections(original, ids), /所选连接已变化/);
  }
  assert.deepEqual(original, before);
});

test("没有metadata的旧分组仍可接收移动，不创建可选集合或分组元数据", () => {
  const original: Workspace = {
    ...emptyWorkspace,
    hosts: [
      { ...newHost(), id: "source", group: "" },
      { ...newHost(), id: "legacy-target", group: "旧组" },
    ],
  };
  const moved = moveConnectionsToGroup(original, ["source"], "旧组");
  assert.equal(moved.hosts[0].group, "旧组");
  assert.equal(moved.hosts[1], original.hosts[1]);
  for (const name of [
    "groups",
    "localTerminals",
    "serialConnections",
    "savedWorkspaces",
  ])
    assert.equal(name in moved, false);
});

test("批量删除四种连接，只级联删除被移除SSH的转发，保留片段和其他工作区原引用", () => {
  const original = workspace();
  const before = structuredClone(original);
  const removed = removeConnections(original, [
    "ssh",
    "local",
    "serial",
    "split",
  ]);
  assert.deepEqual(removed.hosts, [original.hosts[1]]);
  assert.deepEqual(removed.localTerminals, []);
  assert.deepEqual(removed.serialConnections, []);
  assert.deepEqual(removed.savedWorkspaces, [original.savedWorkspaces![1]]);
  assert.deepEqual(removed.tunnels, [original.tunnels[1]]);
  assert.equal(removed.hosts[0], original.hosts[1]);
  assert.equal(removed.savedWorkspaces![0], original.savedWorkspaces![1]);
  assert.equal(removed.snippets, original.snippets);
  assert.deepEqual(removed.snippets[0].hostIds, ["ssh"]);
  assert.equal(removed.groups, original.groups);
  assert.deepEqual(original, before);
});

test("只删除本地连接不影响SSH、转发和其他集合", () => {
  const original = workspace();
  const removed = removeConnections(original, ["local"]);
  assert.equal(removed.hosts, original.hosts);
  assert.equal(removed.tunnels, original.tunnels);
  assert.equal(removed.serialConnections, original.serialConnections);
  assert.equal(removed.savedWorkspaces, original.savedWorkspaces);
  assert.deepEqual(removed.localTerminals, []);
});

test("删除旧工作区的最后一个主机不增加缺失字段", () => {
  const original = { ...emptyWorkspace, hosts: [{ ...newHost(), id: "only" }] };
  const removed = removeConnections(original, ["only"]);
  assert.deepEqual(removed.hosts, []);
  assert.equal(removed.tunnels, original.tunnels);
  for (const name of [
    "groups",
    "localTerminals",
    "serialConnections",
    "savedWorkspaces",
  ])
    assert.equal(name in removed, false);
});

test("验证失败使用调用方翻译，异常不伪装成成功结果", () => {
  const original = workspace();
  const t = (message: string) => `translated:${message}`;
  assert.throws(() => removeConnections(original, ["removed"], t), {
    message: "translated:所选连接已变化，请重新选择。",
  });
  assert.throws(() => moveConnectionsToGroup(original, ["ssh"], "removed", t), {
    message: "translated:目标分组已不存在，请重新选择。",
  });
});
