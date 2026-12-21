import assert from "node:assert/strict";
import test from "node:test";
import {
  broadcastCommandControls,
  broadcastCommandError,
  broadcastCommandInput,
  broadcastTargets,
} from "./broadcastCommand.ts";
import type { SessionGroup } from "./sessionLayout.ts";
import type { Session } from "./sessionTypes.ts";
import { newHost, newSerialConnection } from "./types.ts";

function ssh(key: string): Session {
  return {
    key,
    title: key,
    request: {
      kind: "ssh",
      host: { ...newHost(), id: key, hostname: `${key}.example` },
    },
    directoryRevision: 3,
    history: [],
    historySupported: false,
    status: "running",
  };
}

function split(keys: string[]): SessionGroup {
  let root: SessionGroup["root"] = { type: "leaf", sessionKey: keys[0] };
  for (let index = 1; index < keys.length; index++)
    root = {
      type: "split",
      id: `split-${index}`,
      direction: index % 2 === 0 ? "column" : "row",
      ratio: 0.5,
      first: root,
      second: { type: "leaf", sessionKey: keys[index] },
    };
  return { id: "group", root, focusedKey: keys[0] };
}

test("广播目标仅来自当前分屏，保持窗格顺序和原会话引用", () => {
  const first = ssh("first");
  const second = ssh("second");
  const third = ssh("third");
  const outside = ssh("outside");
  const sessions = [third, outside, first, second];
  const group = split([second.key, first.key, third.key]);
  const before = JSON.stringify(sessions);
  const targets = broadcastTargets(sessions, group, 3);
  assert.deepEqual(targets, [second, first, third]);
  assert.strictEqual(targets[0], second);
  assert.strictEqual(targets[1], first);
  assert.strictEqual(targets[2], third);
  assert.equal(JSON.stringify(sessions), before);
});

test("本地、串口、传输与转发会话均不能成为广播目标", () => {
  const remote = ssh("remote");
  const host = newHost();
  const others: Session[] = [
    { ...ssh("local"), request: { kind: "local" } },
    {
      ...ssh("serial"),
      request: { kind: "serial", profile: newSerialConnection() },
    },
    { ...ssh("sftp"), request: { kind: "sftp", host } },
    {
      ...ssh("scp"),
      request: {
        kind: "scp",
        host,
        localPath: "/fixture/local",
        remotePath: "/fixture/remote",
        direction: "upload",
        recursive: false,
      },
    },
    {
      ...ssh("tunnel"),
      request: {
        kind: "tunnel",
        host,
        tunnel: {
          id: "forward",
          name: "forward",
          hostId: host.id,
          kind: "local",
          listenPort: 8080,
          destinationHost: "localhost",
          destinationPort: 80,
        },
      },
    },
  ];
  assert.deepEqual(
    broadcastTargets(
      [remote, ...others],
      split([remote.key, ...others.map((item) => item.key)]),
      3,
    ),
    [remote],
  );
});

test("锁定、启动、结束、错误、旧数据目录与已关闭窗格不参与广播", () => {
  const remote = ssh("remote");
  const unavailable: Session[] = [
    {
      ...ssh("locked"),
      locked: { pin: true, biometrics: false },
    },
    { ...ssh("starting"), status: "starting" },
    { ...ssh("exited"), status: "exited", exitCode: 0 },
    { ...ssh("error"), status: "error" },
    { ...ssh("old-directory"), directoryRevision: 2 },
  ];
  const group = split([
    "closed-before-render",
    ...unavailable.map((session) => session.key),
    remote.key,
  ]);
  assert.deepEqual(broadcastTargets([remote, ...unavailable], group, 3), [
    remote,
  ]);
  assert.deepEqual(broadcastTargets([remote], undefined, 3), []);
  assert.deepEqual(broadcastTargets([remote], split([remote.key]), 3), []);
  assert.deepEqual(broadcastTargets([remote], group, 4), []);
});

test("单行命令保留原始空格、Unicode 和 shell 语法，只追加一次回车", () => {
  const command = "  printf '%s' '日本語 #中文👩‍💻'; printf '%s' \"$HOME\"  ";
  assert.equal(broadcastCommandError(command), null);
  assert.equal(broadcastCommandInput(command), command + "\r");
  for (const command of ["", "  ", "　", "\u00a0"])
    assert.throws(() => broadcastCommandInput(command), /请填写单行命令/);
});

test("拒绝多行、全部 C0／DEL／C1 控制和 Unicode 行分隔符，不截断或拼接", () => {
  const controls = [
    ...Array.from({ length: 32 }, (_, index) => String.fromCharCode(index)),
    ...Array.from({ length: 33 }, (_, index) =>
      String.fromCharCode(0x7f + index),
    ),
    "\u2028",
    "\u2029",
  ];
  for (const control of controls) {
    const command = `echo before${control}echo after`;
    assert.ok(broadcastCommandControls.test(command));
    assert.equal(
      broadcastCommandError(command),
      "命令只能包含一行，不能包含控制字符。",
    );
    assert.throws(() => broadcastCommandInput(command), /不能包含控制字符/);
  }
  assert.throws(
    () => broadcastCommandInput("echo before\r\necho after"),
    /不能包含控制字符/,
  );
  assert.equal(broadcastCommandControls.test(" "), false);
  assert.equal(broadcastCommandControls.test("printf '👩‍💻'"), false);
});

test("命令大小按包含最终回车的 UTF-8 字节计算，边界内容原样保留", () => {
  const ascii = "a".repeat(1024 * 1024 - 1);
  assert.equal(broadcastCommandInput(ascii), ascii + "\r");
  assert.throws(() => broadcastCommandInput(ascii + "a"), /不能超过 1 MiB/);
  const chinese = "中".repeat(349525);
  assert.equal(
    new TextEncoder().encode(chinese + "\r").byteLength,
    1024 * 1024,
  );
  assert.equal(broadcastCommandInput(chinese), chinese + "\r");
  assert.throws(() => broadcastCommandInput(chinese + "a"), /不能超过 1 MiB/);
  const emoji = "🦀".repeat(262144);
  assert.equal(emoji.length < 1024 * 1024, true);
  assert.throws(() => broadcastCommandInput(emoji), /不能超过 1 MiB/);
});
