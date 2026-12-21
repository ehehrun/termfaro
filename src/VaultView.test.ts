import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { hostGroupNames } from "./hostGroups.ts";
import { emptyVaultConfig, emptyWorkspace, type VaultConfig, type Workspace } from "./types.ts";

type Element = { type: string; props: Record<string, any> };
const remoteWorkspace: Workspace = {
  ...emptyWorkspace,
  snippets: [{ id: "remote", name: "Remote", command: "pwd", group: "" }],
};
const oldConfig = {
  ...emptyVaultConfig,
  url: "https://vault.example.test",
  path: "termato/workspace",
};

// Exercise the component's actual handlers and native call order without a browser.
function mount(invoke: (command: string, args?: any) => Promise<any>) {
  const cells: any[] = [];
  let index = 0;
  let dirty = true;
  let mounted = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const hooks = {
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = initial;
      return [cells[slot], (value: any) => {
        assert.ok(mounted, "state was updated after unmount");
        if (!Object.is(cells[slot], value)) {
          cells[slot] = value;
          dirty = true;
        }
      }];
    },
    useRef(value: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: value };
      return cells[slot];
    },
    useEffect(effect: () => (() => void) | void, deps: unknown[]) {
      const slot = index++;
      const previous = cells[slot];
      if (previous === undefined || deps.some((value, i) => !Object.is(value, previous.deps[i]))) {
        cells[slot] = { deps, cleanup: previous?.cleanup };
        effects.push(() => {
          previous?.cleanup?.();
          cells[slot].cleanup = effect();
        });
      }
    },
    useLayoutEffect(effect: () => (() => void) | void, deps: unknown[]) {
      hooks.useEffect(effect, deps);
    },
  };
  const jsx = (type: string, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  const source = ts.transpileModule(
    readFileSync(new URL("./components/VaultView.tsx", import.meta.url), "utf8"),
    { compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      jsx: ts.JsxEmit.ReactJSX,
      target: ts.ScriptTarget.ES2022,
    } },
  ).outputText;
  runInNewContext(source, {
    exports: exported,
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "@tauri-apps/api/core") return { invoke };
      if (name === "lucide-react") return new Proxy({}, { get: (_, key) => String(key) });
      if (name === "../I18nContext") return { useI18n: () => ({
        t: (key: string, values: Record<string, unknown> = {}) =>
          key.replace(/\{(\w+)\}/g, (_, field: string) => String(values[field])),
      }) };
      if (name === "../types") return { emptyVaultConfig };
      if (name === "../hostGroups") return { hostGroupNames };
      if (name.endsWith(".css")) return {};
      throw new Error("Unexpected module " + name);
    },
  });
  const notices: string[] = [];
  const imports: { workspace: Workspace; source: string; accept: () => void }[] = [];
  const props = {
    workspace: emptyWorkspace,
    desktop: true,
    available: true,
    expectedDirectory: "/data",
    isActive: () => true,
    onSaveConfig: async (_config: VaultConfig, _expectedDirectory: string) => {},
    onImport(workspace: Workspace, source: string, accept: () => void) {
      imports.push({ workspace, source, accept });
    },
    notify(message: string) { notices.push(message); },
  };
  function render() {
    let steps = 0;
    while (dirty) {
      assert.ok(++steps < 20, "render loop");
      dirty = false;
      index = 0;
      effects = [];
      tree = exported.VaultView(props);
      for (const effect of effects) effect();
    }
  }
  function all(type: string) {
    const result: Element[] = [];
    const visit = (node: any) => {
      if (Array.isArray(node)) node.forEach(visit);
      else if (node && typeof node === "object" && "props" in node) {
        if (node.type === type) result.push(node);
        visit(node.props.children);
      }
    };
    visit(tree);
    return result;
  }
  function text(node: any): string {
    if (Array.isArray(node)) return node.map(text).join("");
    if (node && typeof node === "object") return text(node.props.children);
    return node === undefined || node === null ? "" : String(node);
  }
  async function settle() {
    for (let i = 0; i < 8; i++) {
      await Promise.resolve();
      render();
    }
  }
  render();
  return {
    imports,
    notices,
    settle,
    unmount() {
      mounted = false;
      for (const cell of cells) cell?.cleanup?.();
    },
    update(next: Partial<typeof props>) { Object.assign(props, next); dirty = true; render(); },
    text: () => text(tree),
    inputs: () => all("input"),
    button(label: string) {
      const button = all("button").find(item => text(item).includes(label));
      assert.ok(button, "missing button " + label);
      return button;
    },
    authenticate() {
      for (const [placeholder, value] of [
        ["OpenBao Token", "test-token"],
        ["至少 12 个字符", "test archive password"],
      ]) {
        const input = all("input").find(item => item.props.placeholder === placeholder)!;
        input.props.onChange({ target: { value } });
      }
      render();
    },
    async click(label: string) {
      const button = all("button").find(item => text(item).includes(label));
      assert.ok(button, "missing button " + label);
      assert.equal(button.props.disabled, false);
      await button.props.onClick();
      await settle();
    },
  };
}

test("旧默认 Secret 先迁移并预览，确认后下一次显式上传使用新路径和新版本", async () => {
  const calls: { command: string; args: any }[] = [];
  const app = mount(async (command, args) => {
    calls.push({ command, args });
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path")
      return args.config.path === "termato/workspace"
        ? { workspace: remoteWorkspace, version: 7 } : null;
    if (command === "vault_push") return 8;
    throw new Error(command);
  });
  await app.settle();
  app.authenticate();
  await app.click("上传快照");
  assert.deepEqual(calls.map(call => call.command), ["load_vault_config", "vault_migrate_path"]);
  assert.ok(calls.every(call => call.args.expectedDirectory === "/data"));
  assert.equal(app.imports.length, 1);
  assert.strictEqual(app.imports[0].workspace, remoteWorkspace);
  assert.ok(app.inputs().some(input => input.props.value === "termfaro/workspace"));
  app.imports[0].accept();
  await app.settle();
  await app.click("上传快照");
  const upload = calls.find(call => call.command === "vault_push")!.args;
  assert.equal(upload.config.path, "termfaro/workspace");
  assert.equal(upload.expectedVersion, 7);
  assert.equal(app.imports.length, 1);
});

test("取消迁移后的预览不会授权覆盖远程 Secret", async () => {
  const uploads: any[] = [];
  const app = mount(async (command, args) => {
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path")
      return args.config.path === "termato/workspace"
        ? { workspace: remoteWorkspace, version: 7 } : null;
    if (command === "vault_push") {
      uploads.push(args);
      throw new Error("Secret already exists");
    }
    throw new Error(command);
  });
  await app.settle();
  app.authenticate();
  await app.click("上传快照");
  assert.equal(uploads.length, 0);
  await app.click("上传快照");
  assert.equal(uploads[0].expectedVersion, null);
  assert.equal(uploads[0].config.path, "termfaro/workspace");
  assert.match(app.text(), /Secret already exists/);
});

test("已验证为空的旧默认 Secret 首次上传使用新路径且只允许创建", async () => {
  const calls: { command: string; args: any }[] = [];
  const app = mount(async (command, args) => {
    calls.push({ command, args });
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path") return null;
    if (command === "vault_push") return 1;
    throw new Error(command);
  });
  await app.settle();
  app.authenticate();
  await app.click("上传快照");
  assert.deepEqual(calls.map(call => call.command), ["load_vault_config", "vault_migrate_path", "vault_push"]);
  assert.equal(calls[1].args.config.path, "termato/workspace");
  assert.equal(calls[2].args.config.path, "termfaro/workspace");
  assert.equal(calls[2].args.expectedVersion, null);
  assert.equal(app.imports.length, 0);
  assert.ok(app.inputs().some(input => input.props.value === "termfaro/workspace"));
  assert.match(app.text(), /远程版本 1/);
});

test("旧默认 Secret 为空时下载转向新路径，读取失败不伪造工作空间", async () => {
  const calls: { command: string; args: any }[] = [];
  const app = mount(async (command, args) => {
    calls.push({ command, args });
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path") return null;
    if (command === "vault_pull") throw new Error("Secret not found");
    throw new Error(command);
  });
  await app.settle();
  app.authenticate();
  await app.click("下载并预览");
  assert.deepEqual(calls.map(call => call.command), ["load_vault_config", "vault_migrate_path", "vault_pull"]);
  assert.equal(calls[2].args.config.path, "termfaro/workspace");
  assert.equal(app.imports.length, 0);
  assert.ok(app.inputs().some(input => input.props.value === "termfaro/workspace"));
  assert.match(app.text(), /Secret not found/);
});

test("自定义 Secret 路径按原文下载，远程版本只在确认预览后接受", async () => {
  const custom = { ...oldConfig, path: "团队/termato-api/工作空间" };
  const calls: { command: string; args: any }[] = [];
  const app = mount(async (command, args) => {
    calls.push({ command, args });
    if (command === "load_vault_config") return custom;
    if (command === "vault_migrate_path") return null;
    if (command === "vault_pull") return { workspace: remoteWorkspace, version: 9 };
    throw new Error(command);
  });
  await app.settle();
  app.authenticate();
  await app.click("下载并预览");
  assert.deepEqual(calls.map(call => call.command), ["load_vault_config", "vault_migrate_path", "vault_pull"]);
  assert.equal(calls[2].args.config.path, custom.path);
  assert.ok(app.inputs().some(input => input.props.value === custom.path));
  assert.equal(app.imports.length, 1);
  assert.match(app.text(), /尚未读取远程版本/);
  app.imports[0].accept();
  await app.settle();
  assert.match(app.text(), /远程版本 9/);
});

test("迁移失败保留旧配置并显示错误，不继续下载或上传", async () => {
  const calls: string[] = [];
  const app = mount(async (command) => {
    calls.push(command);
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path") throw new Error("Destination changed");
    throw new Error(command);
  });
  await app.settle();
  app.authenticate();
  await app.click("下载并预览");
  assert.deepEqual(calls, ["load_vault_config", "vault_migrate_path"]);
  assert.equal(app.imports.length, 0);
  assert.ok(app.inputs().some(input => input.props.value === "termato/workspace"));
  assert.match(app.text(), /Destination changed/);
});

test("卸载期间迁移完成不再继续下载或上传", async () => {
  for (const label of ["下载并预览", "上传快照"]) {
    let finish!: (value: null) => void;
    const migration = new Promise<null>((resolve) => { finish = resolve; });
    const calls: string[] = [];
    const app = mount(async (command, args) => {
      calls.push(command);
      assert.equal(args.expectedDirectory, "/data");
      if (command === "load_vault_config") return oldConfig;
      if (command === "vault_migrate_path") return migration;
      throw new Error(command);
    });
    await app.settle(); app.authenticate();
    const pending = app.button(label).props.onClick();
    app.unmount(); finish(null); await pending; await app.settle();
    assert.deepEqual(calls, ["load_vault_config", "vault_migrate_path"]);
    assert.equal(app.imports.length, 0);
    assert.equal(app.notices.length, 0);
  }
});

test("父开关已关闭但卸载尚未完成时，也不继续迁移后的远程请求", async () => {
  let active = true;
  let finish!: (value: null) => void;
  const migration = new Promise<null>((resolve) => { finish = resolve; });
  const calls: string[] = [];
  const app = mount(async (command) => {
    calls.push(command);
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path") return migration;
    throw new Error(command);
  });
  app.update({ isActive: () => active });
  await app.settle(); app.authenticate();
  const pending = app.button("上传快照").props.onClick();
  active = false; finish(null); await pending; await app.settle();
  assert.deepEqual(calls, ["load_vault_config", "vault_migrate_path"]);
  assert.equal(app.notices.length, 0);
  app.unmount();
});

test("原生读取迟到与旧预览确认不会写入已卸载组件，重复点击只迁移一次", async () => {
  let finish!: (value: { workspace: Workspace; version: number }) => void;
  const reading = new Promise<{ workspace: Workspace; version: number }>((resolve) => { finish = resolve; });
  const calls: string[] = [];
  const app = mount(async (command, args) => {
    calls.push(command);
    assert.equal(args.expectedDirectory, "/data");
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path") return null;
    if (command === "vault_pull") return reading;
    throw new Error(command);
  });
  await app.settle(); app.authenticate();
  const download = app.button("下载并预览").props.onClick;
  const pending = download(); const duplicate = download();
  await app.settle(); app.unmount();
  finish({ workspace: remoteWorkspace, version: 9 });
  await pending; await duplicate; await app.settle();
  assert.equal(calls.filter((command) => command === "vault_migrate_path").length, 1);
  assert.equal(app.imports.length, 0);

  const preview = mount(async (command) => {
    if (command === "load_vault_config") return oldConfig;
    if (command === "vault_migrate_path") return { workspace: remoteWorkspace, version: 8 };
    throw new Error(command);
  });
  await preview.settle(); preview.authenticate(); await preview.click("下载并预览");
  preview.unmount();
  assert.doesNotThrow(() => preview.imports[0].accept());
});
