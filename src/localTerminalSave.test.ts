import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { snapshotSessionTabs } from "./sessionRestore.ts";
import { sessionLayoutReducer, type SessionLayoutState } from "./sessionLayout.ts";
import type { Session } from "./sessionTypes.ts";
import { emptyWorkspace, newLocalTerminal, type LocalTerminal, type Workspace } from "./types.ts";

const source = ts.createSourceFile(
  "App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
const declarations: ts.FunctionDeclaration[] = [];
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "saveLocalProfile")
    declarations.push(node);
  ts.forEachChild(node, visit);
}
visit(source);
assert.equal(declarations.length, 1);
const compiled = ts.transpileModule(`
  function bind({
    workspace, editingLocalExisting, localEditorSessionKey, saveWorkspace,
    setSessions, setEditingLocalExisting, notify, t,
  }) {
    ${declarations[0].getText(source)}
    return saveLocalProfile;
  }
  globalThis.bindSave = bind;
`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
const context = {
  bindSave: undefined as unknown as (
    scope: Record<string, unknown>,
  ) => (profile: LocalTerminal) => Promise<void>,
};
runInNewContext(compiled, context);

const originalProfile: LocalTerminal = {
  ...newLocalTerminal(),
  id: "original-profile",
  name: "Original profile",
  workingDirectory: "/original directory",
  startupCommand: "printf original\n",
  theme: "nord",
  createdAt: 100,
  lastUsedAt: 200,
};
const savedProfile: LocalTerminal = {
  ...originalProfile,
  id: "saved-profile",
  name: "  Saved terminal  ",
  workingDirectory: "/next launch directory",
  startupCommand: "printf next-launch-only\n",
  theme: "github-light",
};
function local(key: string): Session {
  return {
    key,
    title: "Original " + key,
    request: { kind: "local", profile: originalProfile },
    directoryRevision: 7,
    history: ["private history"],
    historySupported: true,
    status: "running",
    shellReady: true,
    theme: "dracula",
  };
}
const layout: SessionLayoutState = {
  activeGroupId: "split",
  groups: [{
    id: "split",
    focusedKey: "target",
    root: {
      type: "split", id: "divider", direction: "row", ratio: 0.4,
      first: { type: "leaf", sessionKey: "target" },
      second: { type: "leaf", sessionKey: "other" },
    },
  }],
};

function mount(options: {
  save?: (workspace: Workspace) => Promise<void>;
  sessionKey?: string | null;
  editing?: boolean;
} = {}) {
  const target = local("target");
  const other = local("other");
  let sessions = [target, other];
  let activeLayout = layout;
  let editing = options.editing === true;
  const written: Workspace[] = [];
  const notices: string[] = [];
  const workspace: Workspace = { ...emptyWorkspace, localTerminals: [originalProfile] };
  const save = context.bindSave({
    workspace,
    editingLocalExisting: editing,
    localEditorSessionKey: options.sessionKey === undefined ? target.key : options.sessionKey,
    saveWorkspace: async (next: Workspace) => {
      written.push(next);
      if (options.save !== undefined) await options.save(next);
    },
    setSessions(update: (previous: Session[]) => Session[]) { sessions = update(sessions); },
    setEditingLocalExisting(next: boolean) { editing = next; },
    notify(message: string) { notices.push(message); },
    t: (message: string) => message,
  });
  return {
    save, target, other, written, notices,
    get sessions() { return sessions; },
    get layout() { return activeLayout; },
    get editing() { return editing; },
    focusOther() {
      activeLayout = sessionLayoutReducer(activeLayout, { type: "focusSession", sessionKey: other.key });
    },
    closeTarget() {
      sessions = sessions.filter((session) => session.key !== target.key);
      activeLayout = sessionLayoutReducer(activeLayout, { type: "closeSessions", keys: [target.key] });
    },
  };
}

test("保存为本地终端后刷新原tab名称，保留运行请求与分屏，并将新title写入后续会话快照", async () => {
  const app = mount();
  const original = structuredClone(app.target);
  await app.save(savedProfile);
  assert.equal(app.written.length, 1);
  assert.equal(app.written[0].localTerminals?.length, 2);
  assert.equal(app.written[0].localTerminals?.[1].name, savedProfile.name);
  assert.equal(app.sessions[0].title, savedProfile.name);
  assert.deepEqual({ ...app.sessions[0] }, { ...original, title: savedProfile.name });
  assert.equal(app.sessions[0].request, app.target.request);
  assert.equal(app.sessions[0].history, app.target.history);
  assert.equal(app.sessions[1], app.other);
  assert.equal(app.layout, layout);
  assert.equal(app.target.title, original.title);
  assert.equal(app.editing, true);
  assert.deepEqual(app.notices, ["本地终端已保存。"]);
  const snapshot = snapshotSessionTabs(app.layout, app.sessions, new Set([7]));
  assert.equal(snapshot?.sessions[0].key, app.target.key);
  assert.equal(snapshot?.sessions[0].title, savedProfile.name);
  assert.equal(snapshot?.sessions[0].request, app.target.request);
});

test("保存失败不刷新tab、不通知成功，也不改变编辑模式", async () => {
  const failure = new Error("Disk is full");
  const app = mount({ save: async () => { throw failure; } });
  await assert.rejects(app.save(savedProfile), (error) => error === failure);
  assert.equal(app.sessions[0], app.target);
  assert.equal(app.sessions[1], app.other);
  assert.equal(app.editing, false);
  assert.deepEqual(app.notices, []);
});

test("保存等待期间切换焦点仍刷新原tab，原tab已关闭时不复活或误改其他tab", async () => {
  for (const close of [false, true]) {
    let resolve!: () => void;
    const pending = new Promise<void>((done) => { resolve = done; });
    const app = mount({ save: () => pending });
    const saving = app.save(savedProfile);
    app.focusOther();
    if (close) app.closeTarget();
    const currentLayout = app.layout;
    resolve(); await saving;
    assert.equal(app.layout, currentLayout);
    assert.equal(app.layout.groups[0].focusedKey, app.other.key);
    assert.equal(app.sessions.at(-1), app.other);
    assert.equal(app.other.title, "Original other");
    assert.equal(app.sessions.length, close ? 1 : 2);
    if (!close) assert.equal(app.sessions[0].title, savedProfile.name);
  }
});

test("从主机列表编辑配置不改任何运行tab，保留原创建和访问时间", async () => {
  const app = mount({ sessionKey: null, editing: true });
  await app.save({ ...savedProfile, id: originalProfile.id });
  assert.equal(app.sessions[0], app.target);
  assert.equal(app.sessions[1], app.other);
  assert.equal(app.written[0].localTerminals?.length, 1);
  assert.equal(app.written[0].localTerminals?.[0].createdAt, originalProfile.createdAt);
  assert.equal(app.written[0].localTerminals?.[0].lastUsedAt, originalProfile.lastUsedAt);
});
