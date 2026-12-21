import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { resolveAppTheme } from "./appTheme.ts";
import { initialSessionLayout, type SessionLayoutState } from "./sessionLayout.ts";
import { restoreSessionTabs, type SessionRestore, type StoredSessionRestore } from "./sessionRestore.ts";
import { sessionTheme, updateHostThemes } from "./sessionTheme.ts";
import type { Session } from "./sessionTypes.ts";
import { emptyWorkspace, newHost, type Workspace } from "./types.ts";

const source = ts.createSourceFile(
  "App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
const declarations: ts.FunctionDeclaration[] = [];
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "restoreOpenSessions")
    declarations.push(node);
  ts.forEachChild(node, visit);
}
visit(source);
assert.equal(declarations.length, 1);
const compiled = ts.transpileModule(`
  function bind({
    invoke, restoreDirectories, dataDirectoryRevisionRef, sessionRestoreWriter,
    restoreSessionTabs, updateHostThemes, layoutRef, workspaceRef,
    setSessionLayout, setSessions, setRestoreScope, notifyRestoreError,
  }) {
    ${declarations[0].getText(source)}
    return restoreOpenSessions;
  }
  globalThis.bindRestore = bind;
`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
const context = {
  bindRestore: undefined as unknown as (
    scope: Record<string, unknown>,
  ) => (revision: number) => Promise<void>,
};
runInNewContext(compiled, context);

const storedHost = {
  ...newHost(),
  id: "jump-original",
  name: "JumpServer",
  hostname: "original-gateway.example",
  port: 2222,
  username: "original-login",
  jumpserver: { asset: "original-asset", username: "original-root" },
  theme: "github-light" as const,
};
const currentHost = {
  ...storedHost,
  hostname: "edited-gateway.example",
  username: "edited-login",
  jumpserver: { asset: "edited-asset", username: "edited-root" },
  theme: "system" as const,
};
function snapshot(): SessionRestore {
  return {
    groups: [{
      id: "stored-group",
      focusedKey: "stored-session",
      root: { type: "leaf", sessionKey: "stored-session" },
    }],
    sessions: [{
      key: "stored-session",
      title: "My jump tab",
      request: { kind: "ssh", host: storedHost },
    }],
  };
}

function mount(
  selected: SessionRestore,
  options: {
    load?: () => Promise<StoredSessionRestore>;
    sessions?: Session[];
    layout?: SessionLayoutState;
  } = {},
) {
  let sessions = options.sessions === undefined ? [] : options.sessions;
  let layout = options.layout === undefined ? initialSessionLayout : options.layout;
  let scope: { revision: number; directory: string } | null = null;
  const revision = { current: 7 };
  const calls: string[] = [];
  const errors: unknown[] = [];
  const resets: { directory: string; snapshot: SessionRestore | null }[] = [];
  const directories = new Map<number, string>();
  const workspace: Workspace = { ...emptyWorkspace, hosts: [currentHost] };
  const restore = context.bindRestore({
    invoke: async (command: string) => {
      calls.push(command);
      assert.equal(command, "load_session_restore");
      return options.load === undefined
        ? { directory: "/current-space", snapshot: selected }
        : options.load();
    },
    restoreDirectories: { current: directories },
    dataDirectoryRevisionRef: revision,
    sessionRestoreWriter: {
      reset(directory: string, snapshot: SessionRestore | null) {
        resets.push({ directory, snapshot });
      },
    },
    restoreSessionTabs,
    updateHostThemes,
    layoutRef: { current: layout },
    workspaceRef: { current: workspace },
    setSessionLayout(next: SessionLayoutState) { layout = next; },
    setSessions(update: (previous: Session[]) => Session[]) { sessions = update(sessions); },
    setRestoreScope(next: { revision: number; directory: string }) { scope = next; },
    notifyRestoreError(error: unknown) { errors.push(error); },
  });
  return {
    restore, revision, calls, errors, resets, directories,
    get sessions() { return sessions; },
    get layout() { return layout; },
    get scope() { return scope; },
  };
}

test("恢复跳板机只刷新当前主机主题，旧连接参数与空闲布局保留且重复恢复不重读", async () => {
  const selected = snapshot();
  const original = structuredClone(selected);
  const app = mount(selected);
  await app.restore(7);
  assert.deepEqual(app.errors, []);
  assert.equal(app.sessions.length, 1);
  const restored = app.sessions[0];
  assert.ok(restored.request.kind === "ssh");
  assert.deepEqual(restored.request.host, { ...storedHost, theme: "system" });
  assert.equal(restored.request.host.hostname, storedHost.hostname);
  assert.equal(restored.request.host.username, storedHost.username);
  assert.equal(restored.request.host.jumpserver, storedHost.jumpserver);
  assert.equal(restored.key, "stored-session");
  assert.equal(restored.title, "My jump tab");
  assert.equal(restored.status, "idle");
  assert.equal(restored.directoryRevision, 7);
  assert.equal(restored.expectedDirectory, "/current-space");
  assert.deepEqual(restored.history, []);
  assert.equal(restored.historySupported, false);
  assert.equal(sessionTheme(restored, "termfaro-dark"), "system");
  assert.equal(resolveAppTheme(sessionTheme(restored, "termfaro-dark"), true).colorScheme, "dark");
  assert.deepEqual(app.layout.groups, selected.groups);
  assert.equal(app.layout.activeGroupId, null);
  assert.deepEqual(selected, original);
  assert.equal(app.resets[0].snapshot, selected);
  assert.equal(app.scope?.directory, "/current-space");
  await app.restore(7);
  assert.deepEqual(app.calls, ["load_session_restore"]);
  assert.equal(app.sessions.length, 1);
  assert.equal(app.resets.length, 1);
});

test("恢复主题刷新不改其他目录仍在运行的同ID主机会话", async () => {
  const selected = snapshot();
  const original = structuredClone(selected);
  const live: Session = {
    key: "other-space-session",
    title: "Other space",
    request: { kind: "ssh", host: storedHost },
    directoryRevision: 4,
    status: "running",
    history: ["live-history"],
    historySupported: true,
    shellReady: true,
  };
  const liveGroup: SessionLayoutState["groups"][number] = {
    id: "other-space-group",
    focusedKey: live.key,
    root: { type: "leaf", sessionKey: live.key },
  };
  const app = mount(selected, {
    sessions: [live],
    layout: { groups: [liveGroup], activeGroupId: liveGroup.id },
  });
  await app.restore(7);
  assert.deepEqual(app.errors, []);
  assert.equal(app.sessions.length, 2);
  assert.equal(app.sessions[0], live);
  assert.equal(live.request.kind === "ssh" && live.request.host.theme, "github-light");
  assert.equal(live.status, "running");
  assert.deepEqual(live.history, ["live-history"]);
  assert.equal(live.shellReady, true);
  assert.equal(app.layout.groups[0], liveGroup);
  assert.equal(app.layout.activeGroupId, liveGroup.id);
  assert.equal(sessionTheme(app.sessions[1], "termfaro-dark"), "system");
  assert.deepEqual(selected, original);
  assert.deepEqual(app.calls, ["load_session_restore"]);
});

test("切换目录后忽略迟到恢复，不合并会话或改变新空间的恢复状态", async () => {
  const selected = snapshot();
  let resolve!: (value: StoredSessionRestore) => void;
  const pending = new Promise<StoredSessionRestore>((done) => { resolve = done; });
  const app = mount(selected, { load: () => pending });
  const loading = app.restore(7);
  app.revision.current = 8;
  resolve({ directory: "/old-space", snapshot: selected });
  await loading;
  assert.deepEqual(app.errors, []);
  assert.equal(app.sessions.length, 0);
  assert.equal(app.layout, initialSessionLayout);
  assert.equal(app.scope, null);
  assert.equal(app.resets.length, 0);
  assert.equal(app.directories.size, 0);
  assert.deepEqual(app.calls, ["load_session_restore"]);
});
