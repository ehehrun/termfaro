import assert from "node:assert/strict";
import test from "node:test";
import { sameHostConnection } from "./hostIdentity.ts";
import { savedWorkspaceLeaves } from "./savedWorkspace.ts";
import {
  newHost,
  newLocalTerminal,
  newSerialConnection,
  type HealthScanTask,
  type Host,
  type SavedWorkspace,
  type Workspace,
} from "./types.ts";
import {
  mergeWorkspaceImport,
  planWorkspaceImport,
  type ImportChoice,
  type WorkspaceImportPlan,
} from "./workspaceImport.ts";

const host = (id: string, hostname = id): Host => ({
  ...newHost(),
  id,
  name: id,
  hostname,
  username: "ops",
});
const workspace = (hosts: Host[] = []): Workspace => ({
  version: 1,
  hosts,
  snippets: [],
  tunnels: [],
});
const choose = (plan: WorkspaceImportPlan, choice: ImportChoice) =>
  new Map(plan.conflicts.map((conflict) => [conflict.key, choice]));
const scan = (id: string, hostIds: string[]): HealthScanTask => ({
  id,
  name: " 原始扫描任务 ",
  hostIds,
  checks: {
    cpu: { warning: 85, critical: 95 },
    memory: null,
    disk: null,
    docker: null,
    nginx: null,
    ports: [],
  },
  overrides: [],
});

test("host-only import retains every unrelated collection, record, optional field and original value", () => {
  const existing = host("existing");
  const current: Workspace = {
    ...workspace([existing]),
    snippets: [
      {
        id: "snippet",
        name: "original",
        command: "echo 原文",
        group: "original",
        hostIds: [existing.id],
        icon: "🤖",
      },
    ],
    tunnels: [
      {
        id: "tunnel",
        name: "forward",
        hostId: existing.id,
        kind: "local",
        listenPort: 3000,
        destinationHost: "127.0.0.1",
        destinationPort: 3001,
      },
    ],
    groups: [{ name: "original", icon: "cloud", color: "#0088cc" }],
    localTerminals: [
      {
        ...newLocalTerminal(),
        id: "local",
        workingDirectory: "~/原目录",
        startupCommand: "echo keep",
      },
    ],
    serialConnections: [
      {
        ...newSerialConnection(),
        id: "serial",
        port: "/dev/cu.test",
        baudRate: 115200,
      },
    ],
    savedWorkspaces: [
      {
        id: "split",
        name: "original split",
        group: "original",
        favorite: true,
        focusedIndex: 1,
        root: {
          type: "split",
          direction: "row",
          ratio: 0.37,
          first: {
            type: "leaf",
            kind: "ssh",
            profileId: existing.id,
            title: "original",
          },
          second: {
            type: "leaf",
            kind: "local",
            profileId: "local",
            title: "shell",
          },
        },
      },
    ],
  };
  const original = structuredClone(current);
  const incoming = workspace([host("new")]);
  const next = mergeWorkspaceImport(
    planWorkspaceImport(current, incoming),
    new Map(),
  );
  assert.deepEqual(
    next.hosts.map((entry) => entry.id),
    ["existing", "new"],
  );
  for (const field of [
    "snippets",
    "tunnels",
    "groups",
    "localTerminals",
    "serialConnections",
    "savedWorkspaces",
  ] as const) {
    assert.deepEqual(next[field], original[field]);
    assert.strictEqual(next[field]![0], current[field]![0]);
  }
  assert.deepEqual(current, original);
  assert.deepEqual(incoming, workspace([incoming.hosts[0]]));
});

test("empty incoming arrays never clear existing data, while absent legacy fields remain absent", () => {
  const current = workspace([host("keep")]);
  const next = mergeWorkspaceImport(
    planWorkspaceImport(current, workspace()),
    new Map(),
  );
  assert.strictEqual(next.hosts[0], current.hosts[0]);
  for (const key of [
    "groups",
    "localTerminals",
    "serialConnections",
    "savedWorkspaces",
    "healthScans",
  ])
    assert.equal(key in next, false);
});

test("host imports distinguish connection protocols while legacy absence still means SSH", () => {
  const ssh = host("ssh", "same.example");
  const telnet = { ...ssh, id: "telnet", protocol: "telnet" } as const;
  const vnc = { ...ssh, id: "vnc", protocol: "vnc" } as const;
  const plan = planWorkspaceImport(workspace([ssh]), workspace([telnet, vnc]));
  assert.deepEqual(plan.conflicts, []);
  assert.deepEqual(mergeWorkspaceImport(plan, new Map()).hosts, [ssh, telnet, vnc]);
  assert.equal(sameHostConnection(ssh, { ...ssh, protocol: "ssh" }), true);
  assert.equal(sameHostConnection(ssh, telnet), false);
  assert.equal(sameHostConnection(telnet, vnc), false);
});

test("same-ID differences require explicit choice; keep existing preserves credential and all fields", () => {
  const old = {
    ...host("same"),
    credentialId: "stored-credential",
    note: "keep this",
    favorite: true,
  };
  const fresh = { ...host("same"), hostname: "new.example", note: "new" };
  const current = workspace([old, host("unrelated")]);
  const plan = planWorkspaceImport(current, workspace([fresh]));
  assert.equal(plan.conflicts.length, 1);
  assert.throws(() => mergeWorkspaceImport(plan, new Map()), /逐项选择/);
  const kept = mergeWorkspaceImport(plan, choose(plan, "existing"));
  assert.strictEqual(kept.hosts[0], old);
  const replaced = mergeWorkspaceImport(plan, choose(plan, "incoming"));
  assert.strictEqual(replaced.hosts[0], fresh);
  assert.strictEqual(replaced.hosts[1], current.hosts[1]);
});

test("same-destination different-ID conflicts keep imported associations on the existing selected host", () => {
  const current = workspace([
    { ...host("termfaro-id", "server.example"), credentialId: "credential" },
  ]);
  const incoming: Workspace = {
    ...workspace([host("electerm-id", "server.example")]),
    snippets: [
      {
        id: "new-snip",
        name: "run",
        command: "pwd",
        group: "",
        hostIds: ["electerm-id"],
      },
    ],
    tunnels: [
      {
        id: "new-tunnel",
        name: "t",
        hostId: "electerm-id",
        kind: "dynamic",
        listenPort: 1080,
        destinationHost: "",
        destinationPort: 0,
      },
    ],
    savedWorkspaces: [
      {
        id: "new-layout",
        name: "layout",
        group: "",
        favorite: false,
        focusedIndex: 0,
        root: {
          type: "split",
          direction: "column",
          ratio: 0.61,
          first: {
            type: "leaf",
            kind: "sftp",
            profileId: "electerm-id",
            title: "files",
          },
          second: {
            type: "leaf",
            kind: "ssh",
            profileId: "electerm-id",
            title: "shell",
          },
        },
      },
    ],
  };
  const before = structuredClone(incoming);
  const plan = planWorkspaceImport(current, incoming);
  const next = mergeWorkspaceImport(plan, choose(plan, "existing"));
  assert.deepEqual(
    next.hosts.map((h) => h.id),
    ["termfaro-id"],
  );
  assert.equal(next.hosts[0].credentialId, "credential");
  assert.deepEqual(next.snippets[0].hostIds, ["termfaro-id"]);
  assert.equal(next.tunnels[0].hostId, "termfaro-id");
  assert.deepEqual(next.savedWorkspaces![0].root, {
    type: "split",
    direction: "column",
    ratio: 0.61,
    first: {
      type: "leaf",
      kind: "sftp",
      profileId: "termfaro-id",
      title: "files",
    },
    second: {
      type: "leaf",
      kind: "ssh",
      profileId: "termfaro-id",
      title: "shell",
    },
  });
  assert.deepEqual(incoming, before);
});

test("using a different imported host ID changes only the explicitly matched host and its existing references", () => {
  const current: Workspace = {
    ...workspace([host("old-id", "server.example"), host("other")]),
    snippets: [
      {
        id: "snip",
        name: "bound",
        command: "pwd",
        group: "",
        hostIds: ["old-id", "other"],
      },
    ],
    tunnels: [
      {
        id: "tunnel",
        name: "forward",
        hostId: "old-id",
        kind: "dynamic",
        listenPort: 1080,
        destinationHost: "",
        destinationPort: 0,
      },
    ],
    savedWorkspaces: [
      {
        id: "layout",
        name: "layout",
        group: "",
        favorite: false,
        focusedIndex: 0,
        root: {
          type: "split",
          direction: "row",
          ratio: 0.25,
          first: {
            type: "leaf",
            kind: "ssh",
            profileId: "old-id",
            title: "keep title",
          },
          second: {
            type: "leaf",
            kind: "serial",
            profileId: "not-ssh",
            title: "serial",
          },
        },
      },
    ],
  };
  const original = structuredClone(current);
  const fresh = host("new-id", "server.example");
  const plan = planWorkspaceImport(current, workspace([fresh]));
  const next = mergeWorkspaceImport(plan, choose(plan, "incoming"));
  assert.deepEqual(
    next.hosts.map((h) => h.id),
    ["new-id", "other"],
  );
  assert.deepEqual(next.snippets[0].hostIds, ["new-id", "other"]);
  assert.equal(next.tunnels[0].hostId, "new-id");
  const root = next.savedWorkspaces![0].root;
  assert.equal(root.type, "split");
  if (root.type !== "split") assert.fail();
  assert.deepEqual(root.first, {
    type: "leaf",
    kind: "ssh",
    profileId: "new-id",
    title: "keep title",
  });
  assert.deepEqual(root.second, {
    type: "leaf",
    kind: "serial",
    profileId: "not-ssh",
    title: "serial",
  });
  assert.equal(root.ratio, 0.25);
  assert.deepEqual(current, original);
});

test("saved Telnet and VNC panes follow the selected host records on either side", () => {
  const localHosts = [
    { ...host("local-telnet", "console.test"), protocol: "telnet", port: 23, username: "" },
    { ...host("local-vnc", "desktop.test"), protocol: "vnc", port: 5900, username: "" },
  ] as const;
  const incomingHosts = localHosts.map((entry) => ({ ...entry, id: `incoming-${entry.protocol}` }));
  function layout(id: string, hosts: readonly Host[]): SavedWorkspace {
    return {
      id, name: id, group: "", favorite: false, focusedIndex: 1,
      root: {
        type: "split", direction: "row", ratio: 0.5,
        first: { type: "leaf", kind: "telnet", profileId: hosts[0].id, title: "Telnet" },
        second: { type: "leaf", kind: "vnc", profileId: hosts[1].id, title: "VNC" },
      },
    };
  }
  const plan = planWorkspaceImport(
    { ...workspace([...localHosts]), savedWorkspaces: [layout("local", localHosts)] },
    { ...workspace(incomingHosts), savedWorkspaces: [layout("incoming", incomingHosts)] },
  );
  assert.equal(plan.conflicts.length, 2);
  for (const choice of ["existing", "incoming"] as const) {
    const next = mergeWorkspaceImport(plan, choose(plan, choice));
    assert.equal(next.savedWorkspaces!.length, 2);
    const selected = choice === "existing" ? localHosts : incomingHosts;
    for (const saved of next.savedWorkspaces!) {
      assert.deepEqual(
        savedWorkspaceLeaves(saved.root).map(({ kind, profileId }) => [kind, profileId]),
        selected.map(({ protocol, id }) => [protocol, id]),
      );
    }
  }
});

test("identical records compare independently of property order and repeat imports do not duplicate", () => {
  const old = host("same");
  const reordered = Object.fromEntries(
    Object.entries(old).reverse(),
  ) as unknown as Host;
  const current = workspace([old]);
  const plan = planWorkspaceImport(current, workspace([reordered]));
  assert.equal(plan.conflicts.length, 0);
  const next = mergeWorkspaceImport(plan, new Map());
  assert.equal(next.hosts.length, 1);
  assert.strictEqual(next.hosts[0], old);
});

test("original IDs distinguish intentionally separate profiles for the same endpoint", () => {
  const current = workspace([
    host("profile-a", "same.example"),
    host("profile-b", "same.example"),
  ]);
  const plan = planWorkspaceImport(current, structuredClone(current));
  assert.equal(plan.conflicts.length, 0);
  const next = mergeWorkspaceImport(plan, new Map());
  assert.deepEqual(next, current);
  assert.strictEqual(next.hosts[0], current.hosts[0]);
  assert.strictEqual(next.hosts[1], current.hosts[1]);
  assert.throws(
    () =>
      planWorkspaceImport(
        current,
        workspace([host("unknown-id", "same.example")]),
      ),
    /多条已有配置/,
  );
});

test("group metadata and each profile type require independent choices without altering unrelated records", () => {
  const current: Workspace = {
    ...workspace(),
    groups: [{ name: "group", icon: "cloud" }],
    localTerminals: [{ ...newLocalTerminal(), id: "local", name: "old" }],
    serialConnections: [
      { ...newSerialConnection(), id: "serial", baudRate: 9600 },
    ],
  };
  const incoming: Workspace = {
    ...workspace(),
    groups: [{ name: "group", icon: "folder" }],
    localTerminals: [{ ...current.localTerminals![0], name: "new" }],
    serialConnections: [{ ...current.serialConnections![0], baudRate: 115200 }],
  };
  const plan = planWorkspaceImport(current, incoming);
  assert.equal(plan.conflicts.length, 3);
  const choices = choose(plan, "existing");
  choices.set(
    plan.conflicts.find((c) => c.field === "serialConnections")!.key,
    "incoming",
  );
  const next = mergeWorkspaceImport(plan, choices);
  assert.strictEqual(next.groups![0], current.groups![0]);
  assert.strictEqual(next.localTerminals![0], current.localTerminals![0]);
  assert.equal(next.serialConnections![0].baudRate, 115200);
});

test("compound usernames and different jump routes remain distinct; no case folding or trimming", () => {
  const current = workspace([
    {
      ...host("old", "Server"),
      username: "admin#asset",
      proxyJump: "gateway:22",
    },
  ]);
  for (const fresh of [
    { ...current.hosts[0], id: "new", username: "admin#other" },
    { ...current.hosts[0], id: "new", hostname: "server" },
    { ...current.hosts[0], id: "new", proxyJump: "other-gateway:22" },
  ]) {
    const plan = planWorkspaceImport(current, workspace([fresh]));
    assert.equal(plan.conflicts.length, 0);
    assert.equal(mergeWorkspaceImport(plan, new Map()).hosts.length, 2);
  }
});

test("cross-type IDs and ambiguous host matches fail before any workspace mutation", () => {
  const current: Workspace = {
    ...workspace([host("old", "shared.example")]),
    snippets: [{ id: "snippet", name: "snip", command: "pwd", group: "" }],
  };
  const before = structuredClone(current);
  assert.throws(
    () => planWorkspaceImport(current, workspace([host("snippet")])),
    /其他类型/,
  );
  assert.throws(
    () =>
      planWorkspaceImport(
        current,
        workspace([host("a", "shared.example"), host("b", "shared.example")]),
      ),
    /同一已有配置/,
  );
  assert.throws(
    () =>
      planWorkspaceImport(
        current,
        workspace([host("old", "different"), host("new", "shared.example")]),
      ),
    /同一已有配置/,
  );
  assert.deepEqual(current, before);
});

test("health scan imports preserve raw task fields, missing host references and explicit same-ID choices", () => {
  const original = scan("health", ["existing", "removed-host"]);
  original.overrides = [
    { hostId: "removed-host", checks: { ...original.checks, ports: [443] } },
  ];
  const current: Workspace = {
    ...workspace([host("existing")]),
    healthScans: [original],
  };
  const unrelated = mergeWorkspaceImport(
    planWorkspaceImport(current, workspace([host("new")])),
    new Map(),
  );
  assert.equal(unrelated.healthScans![0], original);
  assert.deepEqual(unrelated.healthScans![0].hostIds, [
    "existing",
    "removed-host",
  ]);
  const incoming: Workspace = {
    ...workspace(),
    healthScans: [
      {
        ...original,
        name: "Imported task",
        checks: { ...original.checks, ports: [8443] },
      },
    ],
  };
  const before = structuredClone(current);
  const plan = planWorkspaceImport(current, incoming);
  assert.equal(plan.conflicts[0].field, "healthScans");
  assert.throws(() => mergeWorkspaceImport(plan, new Map()), /逐项选择/);
  assert.equal(
    mergeWorkspaceImport(plan, choose(plan, "existing")).healthScans![0],
    original,
  );
  assert.equal(
    mergeWorkspaceImport(plan, choose(plan, "incoming")).healthScans![0],
    incoming.healthScans![0],
  );
  assert.deepEqual(current, before);
});

test("health scan host IDs and per-host checks follow the user's existing-host import choice", () => {
  const current = workspace([host("existing", "same.example")]);
  const task = scan("incoming-health", ["incoming", "removed-host"]);
  task.overrides = [
    { hostId: "incoming", checks: { ...task.checks, ports: [443, 8443] } },
  ];
  const incoming: Workspace = {
    ...workspace([host("incoming", "same.example")]),
    healthScans: [task],
  };
  const before = structuredClone(incoming);
  const plan = planWorkspaceImport(current, incoming);
  const next = mergeWorkspaceImport(plan, choose(plan, "existing"));
  assert.deepEqual(next.healthScans![0].hostIds, ["existing", "removed-host"]);
  assert.equal(next.healthScans![0].overrides[0].hostId, "existing");
  assert.equal(
    next.healthScans![0].overrides[0].checks,
    task.overrides[0].checks,
  );
  assert.equal(next.healthScans![0].checks, task.checks);
  assert.deepEqual(incoming, before);
});

test("existing health task references follow an explicitly replaced host without cross-kind ID collisions", () => {
  const original = scan("health", ["existing", "removed-host"]);
  original.overrides = [
    { hostId: "existing", checks: { ...original.checks, ports: [443] } },
  ];
  const current: Workspace = {
    ...workspace([host("existing", "same.example")]),
    healthScans: [original],
  };
  const plan = planWorkspaceImport(
    current,
    workspace([host("incoming", "same.example")]),
  );
  const next = mergeWorkspaceImport(plan, choose(plan, "incoming"));
  assert.deepEqual(next.healthScans![0].hostIds, ["incoming", "removed-host"]);
  assert.equal(next.healthScans![0].overrides[0].hostId, "incoming");
  assert.equal(
    next.healthScans![0].overrides[0].checks,
    original.overrides[0].checks,
  );
  assert.throws(
    () => planWorkspaceImport(current, workspace([host("health")])),
    /其他类型/,
  );
  assert.throws(
    () =>
      planWorkspaceImport(current, {
        ...workspace(),
        healthScans: [scan("existing", ["existing"])],
      }),
    /其他类型/,
  );
});
