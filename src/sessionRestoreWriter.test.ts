import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate } from "node:timers/promises";
import type { SessionRestore } from "./sessionRestore.ts";
import { createSessionRestoreWriter } from "./sessionRestoreWriter.ts";

function snapshot(key: string): SessionRestore {
  return {
    groups: [{ id: key, root: { type: "leaf", sessionKey: key }, focusedKey: key }],
    sessions: [{ key, title: key, request: { kind: "local" } }],
  };
}

test("恢复基准不落盘，短时间的变动只写最后一份", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const saved: (SessionRestore | null)[] = [];
  const writer = createSessionRestoreWriter(
    async (_, value) => {
      saved.push(value);
    },
    (error) => assert.fail(String(error)),
  );
  context.after(writer.dispose);

  writer.reset("/workspace", snapshot("initial"));
  writer.schedule(snapshot("initial"));
  context.mock.timers.tick(150);
  assert.deepEqual(saved, []);

  writer.schedule(snapshot("first"));
  context.mock.timers.tick(100);
  writer.schedule(snapshot("last"));
  context.mock.timers.tick(149);
  assert.deepEqual(saved, []);
  context.mock.timers.tick(1);
  assert.deepEqual(saved, [snapshot("last")]);
  await writer.flush();
});

test("冲刷在途写入后保存最新状态，包括撤销到原来的空快照", async (context) => {
  let release!: () => void;
  const firstWrite = new Promise<void>((resolve) => {
    release = resolve;
  });
  const saved: (SessionRestore | null)[] = [];
  const writer = createSessionRestoreWriter(
    async (_, value) => {
      saved.push(value);
      if (saved.length === 1) await firstWrite;
    },
    (error) => assert.fail(String(error)),
  );
  context.after(writer.dispose);

  writer.reset("/workspace", null);
  writer.schedule(snapshot("opened"));
  const inFlight = writer.flush();
  writer.schedule(snapshot("second"));
  writer.schedule(null);
  const flushed = writer.flush();
  assert.deepEqual(saved, [snapshot("opened")]);
  release();
  await Promise.all([inFlight, flushed]);
  assert.deepEqual(saved, [snapshot("opened"), null]);
});

test("切换目录后丢弃旧的排队状态并等待在途写入结束", async (context) => {
  let failOldWrite!: (reason: Error) => void;
  const oldWrite = new Promise<void>((_resolve, reject) => {
    failOldWrite = reject;
  });
  const saved: [string, SessionRestore | null][] = [];
  const writer = createSessionRestoreWriter(
    async (directory, value) => {
      saved.push([directory, value]);
      if (directory === "/previous") await oldWrite;
    },
    (error) => assert.fail(String(error)),
  );
  context.after(writer.dispose);

  writer.reset("/previous", null);
  writer.schedule(snapshot("already-dispatched"));
  const previous = writer.flush();
  writer.schedule(snapshot("stale"));
  writer.reset("/current", snapshot("restored"));
  writer.schedule(snapshot("new"));
  const current = writer.flush();
  assert.deepEqual(saved, [["/previous", snapshot("already-dispatched")]]);
  failOldWrite(new Error("old workspace closed"));
  await Promise.all([previous, current]);
  assert.deepEqual(saved, [
    ["/previous", snapshot("already-dispatched")],
    ["/current", snapshot("new")],
  ]);
});

test("后台失败只报告一次并保留待保存内容供显式重试", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const failure = new Error("disk full");
  const errors: unknown[] = [];
  const attempts: (SessionRestore | null)[] = [];
  const writer = createSessionRestoreWriter(
    async (_, value) => {
      attempts.push(value);
      if (attempts.length === 1) throw failure;
    },
    (error) => errors.push(error),
  );
  context.after(writer.dispose);

  writer.reset("/workspace", null);
  writer.schedule(snapshot("pending"));
  context.mock.timers.tick(150);
  await setImmediate();
  assert.deepEqual(errors, [failure]);
  context.mock.timers.tick(1_000);
  assert.deepEqual(attempts, [snapshot("pending")]);
  await writer.flush();
  assert.deepEqual(attempts, [snapshot("pending"), snapshot("pending")]);
});
