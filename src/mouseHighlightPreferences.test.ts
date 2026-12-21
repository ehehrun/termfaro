import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setImmediate } from "node:timers/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { defaultMouseHighlight, type MouseHighlightSettings } from "./mouseHighlight.ts";
import type { UiPreferences } from "./fonts";
import { emptyWorkspace } from "./types.ts";

const app = ts.createSourceFile(
  "App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
let source = "";
let openDirectory = "";
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "saveMouseHighlight")
    source = node.getText(app);
  if (ts.isFunctionDeclaration(node) && node.name?.text === "openDataDirectory")
    openDirectory = node.getText(app);
  ts.forEachChild(node, visit);
}
visit(app);
assert.ok(source, "App must expose the actual save handler to this test");
assert.ok(openDirectory, "App must expose the actual directory handler to this test");
const compiled = ts.transpileModule(source + "\n" + openDirectory +
  "\nexports.save = saveMouseHighlight; exports.openDirectory = openDataDirectory;", {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
}).outputText;

function deferred() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function fixture(invoke: (command: string, args: any) => Promise<void> = async () => {}) {
  const preferences = Object.freeze({
    theme: "nord",
    appearance: "system",
    appFont: Object.freeze({ kind: "system", family: "Original App Font" }),
    terminalFont: Object.freeze({ kind: "system", family: "Menlo" }),
    language: "ja",
    cloudSyncEnabled: true,
    mouseHighlight: Object.freeze({ enabled: false, color: "#facc15", opacity: 0.7 }),
  } satisfies UiPreferences);
  const draft = { unchanged: true };
  const state = {
    calls: [] as { command: string; args: any }[],
    applied: [] as any[],
    saving: [] as boolean[],
    themeErrors: [] as string[],
  };
  const context: Record<string, any> = {
    exports: {},
    desktop: true,
    isMac: true,
    ready: true,
    workspaceChecked: true,
    workspaceLocked: false,
    saveInFlight: { current: false },
    unlockInFlight: { current: false },
    preferences,
    preferencesRef: { current: preferences },
    mouseHighlightDirectoryRevision: 0,
    dataDirectoryRevisionRef: { current: 0 },
    defaultMouseHighlight,
    preferencesDraft: { current: draft },
    t: (key: string) => key,
    setSaving: (saving: boolean) => state.saving.push(saving),
    setMouseHighlightSaving() {},
    setPreferences: (next: unknown) => state.applied.push(next),
    setThemeError: (message: string) => state.themeErrors.push(message),
    async invoke(command: string, args: unknown) {
      state.calls.push({ command, args });
      await invoke(command, args);
    },
  };
  runInNewContext(compiled, context);
  return {
    save: context.exports.save as (settings: MouseHighlightSettings) => Promise<void>,
    openDirectory: context.exports.openDirectory as (directory: string) => Promise<unknown>,
    context, preferences, draft, state,
  };
}

const settings = Object.freeze({ enabled: true, color: "#abcDEF", opacity: 0.35, size: 48 });

test("鼠标高亮先应用全桌面，再保存偏好；两步成功后更新状态并保留其余原字段", async () => {
  const applying = deferred();
  const persisting = deferred();
  const f = fixture(command => command === "apply_mouse_highlight" ? applying.promise : persisting.promise);
  const saving = f.save(settings);
  assert.equal(f.context.saveInFlight.current, true);
  assert.deepEqual(f.state.saving, [true]);
  assert.equal(f.state.applied.length, 0);
  assert.equal(f.context.preferencesDraft.current, f.draft);
  assert.equal(f.state.calls.length, 1);
  assert.equal(f.state.calls[0].command, "apply_mouse_highlight");
  assert.equal(f.state.calls[0].args.settings, settings);
  assert.equal(f.state.calls[0].args.requestPermission, undefined);
  applying.resolve();
  await setImmediate();
  assert.equal(f.state.calls.length, 2);
  assert.equal(f.state.calls[1].command, "save_preferences");
  assert.equal(f.state.applied.length, 0);
  assert.equal(f.context.preferencesDraft.current, f.draft);
  const next = f.state.calls[1].args.preferences;
  assert.equal(next.mouseHighlight, settings);
  assert.deepEqual(Object.keys(next).sort(), Object.keys(f.preferences).sort());
  for (const key of Object.keys(f.preferences))
    if (key !== "mouseHighlight")
      assert.equal(next[key], f.preferences[key as keyof typeof f.preferences]);
  assert.equal(f.preferences.mouseHighlight.enabled, false);

  persisting.resolve();
  await saving;
  assert.equal(f.state.applied.length, 1);
  assert.equal(f.state.applied[0], next);
  assert.equal(f.context.preferencesDraft.current, null);
  assert.deepEqual(f.state.themeErrors, [""]);
  assert.deepEqual(f.state.saving, [true, false]);
  assert.equal(f.context.saveInFlight.current, false);
});

test("全桌面应用失败时明确拒绝，不写入偏好或应用新状态，随后可重试", async () => {
  const failure = new Error("Native overlay could not be created");
  let attempts = 0;
  const f = fixture(async command => {
    if (command === "apply_mouse_highlight" && ++attempts === 1) throw failure;
  });
  await assert.rejects(f.save(settings), error => error === failure);
  assert.equal(f.state.calls.length, 1);
  assert.equal(f.state.calls[0].command, "apply_mouse_highlight");
  assert.equal(f.state.applied.length, 0);
  assert.equal(f.context.preferencesDraft.current, f.draft);
  assert.equal(f.context.saveInFlight.current, false);
  await f.save(settings);
  assert.deepEqual(f.state.calls.map(({ command }) => command), [
    "apply_mouse_highlight", "apply_mouse_highlight", "save_preferences",
  ]);
  assert.equal(f.state.applied.length, 1);
  assert.equal(f.state.applied[0].mouseHighlight, settings);
});

test("偏好保存失败恢复原鼠标高亮，保留草稿和原存储错误，随后可重试", async () => {
  const failure = new Error("Preferences file is read-only");
  let attempts = 0;
  const f = fixture(async command => {
    if (command === "save_preferences" && ++attempts === 1) throw failure;
  });
  await assert.rejects(f.save(settings), error => error === failure);
  assert.deepEqual(f.state.calls.map(({ command }) => command), [
    "apply_mouse_highlight", "save_preferences", "apply_mouse_highlight",
  ]);
  assert.equal(f.state.calls[0].args.settings, settings);
  assert.equal(f.state.calls[2].args.settings, f.preferences.mouseHighlight);
  assert.equal(f.state.applied.length, 0);
  assert.deepEqual(f.state.themeErrors, []);
  assert.equal(f.context.preferencesDraft.current, f.draft);
  assert.equal(f.context.saveInFlight.current, false);
  assert.deepEqual(f.state.saving, [true, false]);
  await f.save(settings);
  assert.equal(f.state.calls.length, 5);
  assert.equal(f.state.applied.length, 1);
  assert.equal(f.state.applied[0].mouseHighlight, settings);
  assert.deepEqual(f.state.saving, [true, false, true, false]);
});

test("旧偏好缺少鼠标高亮配置时，保存失败恢复默认关闭、透明度0.7", async () => {
  const failure = new Error("Storage write failed");
  const f = fixture(async command => {
    if (command === "save_preferences") throw failure;
  });
  const { mouseHighlight: _oldHighlight, ...legacyPreferences } = f.preferences;
  f.context.preferences = legacyPreferences;
  f.context.preferencesRef.current = legacyPreferences;
  await assert.rejects(f.save(settings), error => error === failure);
  assert.equal(f.state.calls.length, 3);
  assert.equal(f.state.calls[2].args.settings, defaultMouseHighlight);
  assert.equal(f.state.calls[2].args.settings.enabled, false);
  assert.equal(f.state.calls[2].args.settings.opacity, 0.7);
  assert.equal(f.state.applied.length, 0);
});

test("存储与回滚都失败时同时报告两次错误，不伪装保存成功并释放锁", async () => {
  const f = fixture(async (command, args) => {
    if (command === "save_preferences") throw new Error("Preferences file is read-only");
    if (command === "apply_mouse_highlight" && args.settings !== settings)
      throw new Error("Native overlay restore failed");
  });
  await assert.rejects(f.save(settings), error => {
    assert.match(String(error), /Preferences file is read-only/);
    assert.match(String(error), /鼠标高亮恢复失败：.*Native overlay restore failed/);
    return true;
  });
  assert.equal(f.state.calls.length, 3);
  assert.equal(f.state.applied.length, 0);
  assert.deepEqual(f.state.themeErrors, []);
  assert.equal(f.context.preferencesDraft.current, f.draft);
  assert.equal(f.context.saveInFlight.current, false);
  assert.deepEqual(f.state.saving, [true, false]);
});

test("工作区未解锁或尚未就绪时拒绝鼠标高亮保存，不访问原生存储", async () => {
  for (const [key, value] of [
    ["desktop", false], ["ready", false], ["workspaceChecked", false], ["workspaceLocked", true],
  ] as const) {
    const f = fixture();
    f.context[key] = value;
    await assert.rejects(f.save(settings), /请先解锁本地工作区/);
    assert.deepEqual(f.state.calls, []);
    assert.equal(f.state.applied.length, 0);
    assert.deepEqual(f.state.saving, []);
    assert.equal(f.context.preferencesDraft.current, f.draft);
    assert.equal(f.context.saveInFlight.current, false);
  }
});

test("非macOS平台明确拒绝全桌面鼠标高亮，不写入或应用配置", async () => {
  const f = fixture();
  f.context.isMac = false;
  await assert.rejects(f.save(settings), /仅支持 macOS 全桌面鼠标高亮/);
  assert.deepEqual(f.state.calls, []);
  assert.equal(f.state.applied.length, 0);
  assert.deepEqual(f.state.saving, []);
});

test("连续自动保存使用已提交配置，后一次失败恢复前一次而非旧渲染值", async () => {
  const failure = new Error("Second preference write failed");
  let writes = 0;
  const f = fixture(async command => {
    if (command === "save_preferences" && ++writes === 2) throw failure;
  });
  await f.save(settings);
  const committed = f.context.preferencesRef.current;
  assert.equal(f.context.preferences, f.preferences);
  await assert.rejects(f.save({ ...settings, size: 64 }), error => error === failure);
  assert.equal(f.state.calls.at(-1)!.args.settings, settings);
  assert.equal(f.state.calls.at(-1)!.args.requestPermission, undefined);
  assert.equal(f.context.preferencesRef.current, committed);
  assert.equal(f.state.applied.length, 1);
});

test("离开原数据目录的自动保存回调不应用或写入新目录", async () => {
  const f = fixture();
  f.context.dataDirectoryRevisionRef.current = 1;
  await assert.rejects(f.save(settings), /数据目录已切换/);
  assert.deepEqual(f.state.calls, []);
  assert.equal(f.state.applied.length, 0);
});

test("并发保存或解锁不重入保存，不清除正在执行的保存标志", async () => {
  const pending = deferred();
  const f = fixture(() => pending.promise);
  const saving = f.save(settings);
  await assert.rejects(f.save({ ...settings, opacity: 0.8 }), /正在保存本地数据/);
  assert.equal(f.state.calls.length, 1);
  assert.equal(f.context.saveInFlight.current, true);
  assert.equal(f.state.applied.length, 0);
  pending.resolve();
  await saving;
  assert.equal(f.state.applied[0].mouseHighlight, settings);
  assert.equal(f.context.saveInFlight.current, false);

  const unlocking = fixture();
  unlocking.context.unlockInFlight.current = true;
  await assert.rejects(unlocking.save(settings), /正在保存本地数据/);
  assert.deepEqual(unlocking.state.calls, []);
  assert.deepEqual(unlocking.state.saving, []);
  assert.equal(unlocking.context.unlockInFlight.current, true);
});

test("切换至密码目录或目标启动失败时，先关闭旧高亮，不读取或重写目标偏好", async () => {
  for (const failBootstrap of [false, true]) {
    const f = fixture();
    const view = new Map<string, unknown>();
    for (const setter of [
      "setFileTransferHostId", "setDeviceTransferHostIds", "setRestoreScope", "setWorkspace",
      "setCredentials", "setCredentialError", "setEditor", "setGroupEditor", "setLocalEditor",
      "setSerialEditor", "setWorkspaceEditor", "setHostDeletion", "setHostDeletionError",
      "setSshImportOpen", "setSshImportError", "setHealthPreselection", "setSnippetEditor",
      "setSnippetRunTarget", "setPendingImport", "setPasswordUnlockOpen", "setQuery", "setGroup",
      "setHostListFilter", "setMenuOpen", "setConnectDialogOpen", "setConnectInput",
      "setStorageProtection", "setLegacyDirectory", "setWorkspaceLocked", "setWorkspaceChecked",
      "setStartupError", "setDataDirectoryRevision",
    ]) f.context[setter] = (value: unknown) => view.set(setter, value);
    const original = { ...f.preferences, mouseHighlight: settings };
    let currentPreferences: UiPreferences = original;
    let overlay: MouseHighlightSettings = settings;
    Object.assign(f.context, {
      preferences: original,
      preferencesRef: { current: original },
      credentialRequest: { current: null },
      sessionRestoreWriter: { async flush() {} },
      notifyRestoreError: assert.fail,
      broadcastContext: { current: { sessions: [] } },
      workspaceRef: { current: emptyWorkspace },
      emptyWorkspace,
      credentialsRef: { current: [] },
      credentialsLoaded: { current: true },
      cloudSyncEnabledRef: { current: true },
      closeTransferDialog() {},
      dataDirectoryRevisionRef: { current: 7 },
      setPreferences(next: UiPreferences) {
        currentPreferences = next;
      },
      async loadAppData() { assert.fail("A password store must wait for explicit unlock"); },
      notify() {},
    });
    const selected = { directory: "/unopened-target-store", protection: "password" };
    const failure = new Error("Target store bootstrap failed");
    f.context.invoke = async (command: string, args: any) => {
      f.state.calls.push({ command, args });
      if (command === "open_data_directory") return selected;
      if (command === "apply_mouse_highlight") {
        overlay = args.settings;
        return;
      }
      if (command === "bootstrap_app_storage") {
        assert.equal(overlay, defaultMouseHighlight);
        if (failBootstrap) throw failure;
        return selected;
      }
      assert.fail("Unexpected native command " + command);
    };
    if (failBootstrap)
      await assert.rejects(f.openDirectory(selected.directory), error => error === failure);
    else assert.equal(await f.openDirectory(selected.directory), selected);
    assert.deepEqual(f.state.calls.map(({ command }) => command), [
      "open_data_directory", "apply_mouse_highlight", "bootstrap_app_storage",
    ]);
    assert.equal(overlay, defaultMouseHighlight);
    assert.equal(currentPreferences.mouseHighlight, defaultMouseHighlight);
    for (const key of Object.keys(original) as (keyof typeof original)[])
      if (key !== "mouseHighlight") assert.equal(currentPreferences[key], original[key]);
    assert.equal(f.context.preferencesDraft.current, null);
    assert.equal(view.get("setWorkspaceLocked"), true);
    assert.equal(view.get("setWorkspaceChecked"), !failBootstrap);
    assert.equal(view.get("setStartupError"), failBootstrap ? String(failure) : "");
    assert.equal(view.get("setDataDirectoryRevision"), 8);
    assert.equal(f.context.saveInFlight.current, false);
    assert.deepEqual(f.state.saving, [true, false]);
  }
});
