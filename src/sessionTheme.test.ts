import assert from "node:assert/strict";
import test from "node:test";
import { resolveAppTheme } from "./appTheme.ts";
import { sessionTheme, updateHostThemes } from "./sessionTheme.ts";
import type { Session } from "./sessionTypes.ts";
import { newHost, newLocalTerminal, newSerialConnection } from "./types.ts";

test("串口主题遵循会话优先级，更新配色不改正在使用的端口参数", () => {
  const profile = {
    ...newSerialConnection(),
    name: "开发板",
    port: "/dev/cu.board",
    theme: "nord" as const,
  };
  const session: Session = {
    key: "serial",
    title: "自定义串口标题",
    status: "running",
    directoryRevision: 3,
    history: [],
    historySupported: false,
    request: { kind: "serial", profile },
  };
  assert.equal(sessionTheme(session, "monokai"), "nord");
  assert.equal(
    sessionTheme({ ...session, theme: "dracula" }, "monokai"),
    "dracula",
  );
  const otherDirectory = { ...session, key: "other", directoryRevision: 4 };
  const current = [session, otherDirectory];
  const updated = updateHostThemes(
    current,
    [],
    3,
    [],
    [
      {
        ...profile,
        port: "/dev/cu.other",
        baudRate: 115200,
        theme: "vscode-abyss",
      },
    ],
  );
  assert.strictEqual(updated[1], otherDirectory);
  assert.equal(updated[0].title, session.title);
  assert.equal(updated[0].status, "running");
  assert.strictEqual(updated[0].history, session.history);
  assert.deepEqual(updated[0].request, {
    kind: "serial",
    profile: { ...profile, theme: "vscode-abyss" },
  });
  assert.ok(session.request.kind === "serial");
  assert.strictEqual(session.request.profile, profile);
});

function remote(
  key: string,
  hostTheme?: "nord" | "dracula" | "system",
): Session {
  return {
    key,
    title: key,
    status: "running",
    directoryRevision: 0,
    history: ["pwd"],
    historySupported: true,
    request: {
      kind: "ssh",
      host: { ...newHost(), id: key, theme: hostTheme },
    },
  };
}

test("本地配置继承主题，更新主题不替换已启动的目录和命令", () => {
  const profile = {
    ...newLocalTerminal(),
    theme: "nord" as const,
    workingDirectory: "/old dir",
    startupCommand: "printf ready\n",
  };
  const session: Session = {
    key: "local-profile",
    title: "local",
    request: { kind: "local", profile },
    status: "running",
    directoryRevision: 2,
    history: ["pwd"],
    historySupported: true,
  };
  assert.equal(sessionTheme(session, "dracula"), "nord");
  const override: Session = { ...session, theme: "github-light" };
  const updated = updateHostThemes([override], [], 2, [
    {
      ...profile,
      theme: "monokai",
      workingDirectory: "/new dir",
      startupCommand: "different command",
    },
  ]);
  assert.equal(sessionTheme(updated[0], "dracula"), "github-light");
  assert.equal(
    sessionTheme({ ...updated[0], theme: undefined }, "dracula"),
    "monokai",
  );
  assert.equal(updated[0].key, session.key);
  assert.strictEqual(updated[0].history, session.history);
  assert.equal(updated[0].historySupported, session.historySupported);
  if (updated[0].request.kind !== "local")
    throw new Error("Expected local session");
  assert.deepEqual(updated[0].request.profile, {
    ...profile,
    theme: "monokai",
  });
  assert.equal(
    updateHostThemes([session], [], 3, [{ ...profile, theme: "monokai" }])[0],
    session,
  );
});

test("会话覆盖独立于主机与默认终端主题，清除覆盖后重新继承", () => {
  const first = remote("first", "nord");
  const second = remote("second", "dracula");
  const unconfigured = remote("unconfigured");
  const overridden: Session = { ...first, theme: "github-light" };

  assert.equal(sessionTheme(first, "monokai"), "nord");
  assert.equal(sessionTheme(second, "monokai"), "dracula");
  assert.equal(sessionTheme(unconfigured, "monokai"), "monokai");
  assert.equal(sessionTheme(overridden, "monokai"), "github-light");
  assert.equal(sessionTheme(overridden, "one-dark"), "github-light");
  assert.equal(
    sessionTheme({ ...overridden, theme: undefined }, "one-dark"),
    "nord",
  );
  assert.equal(
    first.request.kind === "ssh" && first.request.host.theme,
    "nord",
  );
  assert.equal(first.theme, undefined);
});

test("本地终端与主机主题的跟随系统使用真实系统明暗，不跟随应用的固定明暗", () => {
  const local: Session = {
    key: "local",
    title: "local",
    request: { kind: "local" },
    status: "running",
    directoryRevision: 0,
    history: [],
    historySupported: false,
  };
  const systemHost = remote("system-host", "system");
  const systemLocal: Session = { ...local, theme: "system" };
  assert.equal(sessionTheme(local, "github-light"), "github-light");
  for (const session of [systemHost, systemLocal]) {
    const id = sessionTheme(session, "dracula");
    assert.equal(id, "system");
    assert.equal(resolveAppTheme(id, false).colorScheme, "light");
    assert.equal(resolveAppTheme(id, true).colorScheme, "dark");
    assert.notEqual(
      resolveAppTheme(id, false).style["--background"],
      resolveAppTheme("dracula", false).style["--background"],
    );
  }
});

test("主机主题更新只作用于同目录会话，保留临时覆盖与实际连接参数", () => {
  const originalHost = {
    ...newHost(),
    id: "shared-id",
    name: "original",
    hostname: "original.example",
    username: "original-user",
    theme: "nord" as const,
  };
  const session: Session = {
    ...remote("active"),
    request: { kind: "ssh", host: originalHost },
    theme: "github-light",
  };
  const otherDirectory: Session = {
    ...session,
    key: "other-directory",
    directoryRevision: 1,
  };
  const removed = remote("removed", "nord");
  const sessions = [session, otherDirectory, removed];
  const updatedHost = {
    ...originalHost,
    hostname: "updated.example",
    username: "updated-user",
    theme: "dracula" as const,
  };
  const updated = updateHostThemes(sessions, [updatedHost], 0);
  assert.notStrictEqual(updated, sessions);
  assert.notStrictEqual(updated[0], session);
  assert.strictEqual(updated[1], otherDirectory);
  assert.strictEqual(updated[2], removed);
  assert.equal(updated[0].key, session.key);
  assert.equal(updated[0].status, session.status);
  assert.strictEqual(updated[0].history, session.history);
  assert.equal(updated[0].historySupported, session.historySupported);
  assert.equal(sessionTheme(updated[0], "monokai"), "github-light");
  assert.equal(
    sessionTheme({ ...updated[0], theme: undefined }, "monokai"),
    "dracula",
  );
  assert.equal(
    sessionTheme({ ...updated[1], theme: undefined }, "monokai"),
    "nord",
  );
  assert.equal(updated[0].request.kind, "ssh");
  if (updated[0].request.kind === "ssh")
    assert.deepEqual(updated[0].request.host, {
      ...originalHost,
      theme: "dracula",
    });
  if (session.request.kind === "ssh")
    assert.strictEqual(session.request.host, originalHost);
  assert.strictEqual(updateHostThemes(updated, [updatedHost], 0), updated);
  assert.strictEqual(updateHostThemes(updated, [], 0), updated);
  const reset = updateHostThemes(
    updated,
    [{ ...updatedHost, theme: undefined }],
    0,
  );
  assert.equal(
    sessionTheme({ ...reset[0], theme: undefined }, "monokai"),
    "monokai",
  );
});
