import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { emptyWorkspace, type Workspace } from "./types.ts";
import { formatFileSize } from "./fileTransfer.ts";

type Element = { type: string; props: Record<string, any> };
const compiled = ts.transpileModule(
  readFileSync(new URL("./components/CloudSyncView.tsx", import.meta.url), "utf8"),
  { compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    jsx: ts.JsxEmit.ReactJSX,
    target: ts.ScriptTarget.ES2022,
  } },
).outputText;
const initialSnapshot = { id: "existing.tto", name: "existing.tto", modifiedAt: 1000, size: 1200 };
const savedSnapshot = { id: "new.tto", name: "new.tto", modifiedAt: 2000, size: 1500 };
const remote: Workspace = { ...emptyWorkspace, snippets: [{ id: "remote", name: "Remote", command: "pwd", group: "" }] };
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

function mount(
  override: (command: string, args: any) => Promise<any> | undefined = () => undefined,
  masterPassword = false,
  initialEnabled = true,
) {
  const calls: { command: string; args: any }[] = [];
  const imports: { workspace: Workspace; source: string }[] = [];
  const notices: string[] = [];
  const enabledChanges: boolean[] = [];
  let cloudSyncEnabled = initialEnabled;
  const cells: any[] = [];
  let index = 0;
  let dirty = true;
  let mounted = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const hooks = {
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = typeof initial === "function" ? initial() : initial;
      return [cells[slot], (value: any) => {
        assert.ok(mounted, "state was updated after unmount");
        const next = typeof value === "function" ? value(cells[slot]) : value;
        if (!Object.is(cells[slot], next)) { cells[slot] = next; dirty = true; }
      }];
    },
    useRef(value: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: value };
      return cells[slot];
    },
    useEffect(effect: () => (() => void) | void, deps: any[]) {
      const slot = index++;
      const previous = cells[slot];
      if (previous === undefined || previous.deps.some((value: any, i: number) => !Object.is(value, deps[i]))) {
        cells[slot] = { deps, cleanup: previous?.cleanup };
        effects.push(() => {
          previous?.cleanup?.();
          cells[slot].cleanup = effect();
        });
      }
    },
    useLayoutEffect(effect: () => (() => void) | void, deps: any[]) {
      hooks.useEffect(effect, deps);
    },
  };
  const jsx = (type: string, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  runInNewContext(compiled, {
    exports: exported,
    Date,
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "@tauri-apps/api/core") return { invoke: async (command: string, args: any) => {
        calls.push({ command, args });
        const pending = override(command, args);
        if (pending !== undefined) return pending;
        if (command === "get_data_directory") return { directory: "/data", defaultDirectory: "/data", protection: masterPassword ? "password" : "local" };
        if (command === "load_cloud_sync_enabled") return cloudSyncEnabled;
        if (command === "set_cloud_sync_enabled") {
          cloudSyncEnabled = args.enabled;
          return;
        }
        if (command === "load_cloud_sync_folders") return { icloud: "/iCloud", google: "/Google", onedrive: "/OneDrive" };
        if (command === "list_cloud_sync_snapshots") return [initialSnapshot];
        if (command === "check_cloud_sync_password") return;
        if (command === "save_cloud_sync_snapshot") return savedSnapshot;
        if (command === "read_cloud_sync_snapshot") return remote;
        throw new Error("Unexpected command " + command);
      } };
      if (name === "lucide-react") return new Proxy({}, { get: (_, key) => String(key) });
      if (name === "../I18nContext") return { useI18n: () => ({ language: "en", t: (key: string, values: Record<string, unknown> = {}) => key.replace(/\{(\w+)\}/g, (_, name: string) => String(values[name])) }) };
      if (name === "../fileTransfer") return { formatFileSize };
      if (name === "./VaultView") return { VaultView: "VaultView" };
      if (name === "./Modal") return { Modal: "Modal" };
      if (name.endsWith(".css")) return {};
      throw new Error("Unexpected import " + name);
    },
  });
  const props = {
    workspace: emptyWorkspace,
    desktop: true,
    available: true,
    active: true,
    onSaveConfig: async () => {},
    onImport(workspace: Workspace, source: string) { imports.push({ workspace, source }); },
    onOpenSettings() {},
    onEnabledChange(enabled: boolean) { enabledChanges.push(enabled); },
    notify(message: string) { notices.push(message); },
  };
  function render() {
    let loops = 0;
    while (dirty) {
      assert.ok(++loops < 25, "render loop");
      index = 0; dirty = false; effects = [];
      tree = exported.CloudSyncView(props);
      for (const effect of effects) effect();
    }
  }
  function nodes(type: string) {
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
    return node === undefined || node === null || typeof node === "boolean" ? "" : String(node);
  }
  async function settle() {
    for (let i = 0; i < 18; i++) { await Promise.resolve(); render(); }
  }
  function button(label: string) {
    const node = nodes("button").find((item) => text(item) === label || item.props["aria-label"] === label);
    assert.ok(node, "Missing button " + label);
    return node;
  }
  async function click(label: string) {
    const item = button(label);
    assert.equal(item.props.disabled, false, label);
    const pending = item.props.onClick();
    await settle();
    await pending;
    await settle();
  }
  render();
  return {
    calls, imports, notices, enabledChanges, props, nodes, button, click, settle,
    text: () => text(tree),
    update(next: Partial<typeof props>) { Object.assign(props, next); dirty = true; render(); },
    unmount() {
      mounted = false;
      for (const cell of cells) cell?.cleanup?.();
    },
    hasSecret(value: string) { return JSON.stringify(cells).includes(value); },
    hasStoredPassword(value: string) {
      return cells.some((cell) => cell?.current?.password === value);
    },
    fillPassword(value: string, confirmation = value) {
      const inputs = nodes("input").filter((item) => item.props.type === "password");
      assert.equal(inputs.length, 2);
      inputs[0].props.onChange({ target: { value } });
      inputs[1].props.onChange({ target: { value: confirmation } });
      render();
    },
    submitPassword() { return nodes("form")[0].props.onSubmit({ preventDefault() {} }); },
  };
}

async function configure(app: ReturnType<typeof mount>, password = "Plain secret 8") {
  await app.click("设置口令");
  app.fillPassword(password);
  await app.submitPassword();
  await app.settle();
}

test("默认关闭只读取本地开关，旧目录不自动启用，也不挂载OpenBao", async () => {
  const app = mount(undefined, false, false);
  await app.settle();
  assert.deepEqual(app.calls.map((item) => item.command), [
    "get_data_directory", "load_cloud_sync_enabled",
  ]);
  assert.deepEqual(app.enabledChanges, [false]);
  assert.equal(app.nodes("VaultView").length, 0);
  assert.equal(app.nodes("button").some((item) => item.props["aria-pressed"] !== undefined), false);
  assert.equal(app.button("开启云端同步").props.disabled, false);
  app.unmount();
});

test("开启前等待原生持久化且同步阻止重复点击，再次进入读取已开启状态", async () => {
  let stored = false;
  const setting = deferred<void>();
  const invoke = (command: string, args: any) => {
    if (command === "load_cloud_sync_enabled") return Promise.resolve(stored);
    if (command === "set_cloud_sync_enabled") return setting.promise.then(() => { stored = args.enabled; });
    return undefined;
  };
  const app = mount(invoke, false, false);
  await app.settle();
  const enable = app.button("开启云端同步").props.onClick;
  const pending = enable(); const duplicate = enable();
  await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "set_cloud_sync_enabled").length, 1);
  assert.equal(app.calls.some((item) => item.command === "load_cloud_sync_folders"), false);
  setting.resolve(); await pending; await duplicate; await app.settle();
  assert.equal(app.button("关闭云端同步").props.disabled, false);
  assert.equal(app.calls.find((item) => item.command === "set_cloud_sync_enabled")!.args.expectedDirectory, "/data");
  assert.equal(app.calls.some((item) => item.command === "list_cloud_sync_snapshots"), true);
  app.update({ active: false }); app.update({ active: true }); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "load_cloud_sync_enabled").length, 3);
  app.unmount();
  const reopened = mount(invoke, false, false);
  await reopened.settle();
  assert.equal(reopened.button("关闭云端同步").props.disabled, false);
  assert.equal(reopened.calls.some((item) => item.command === "set_cloud_sync_enabled"), false);
  reopened.unmount();
});

test("开关读取失败保持未知并可重试，启用失败不加载云文件", async () => {
  let fail = true;
  const app = mount((command) => {
    if (command === "load_cloud_sync_enabled" && fail) return Promise.reject(new Error("Preferences unavailable"));
    if (command === "set_cloud_sync_enabled") return Promise.reject(new Error("Write refused"));
    return undefined;
  }, false, false);
  await app.settle();
  assert.match(app.text(), /Preferences unavailable/);
  assert.deepEqual(app.enabledChanges, []);
  assert.equal(app.nodes("button").some((item) => item.props.className === "button primary"), false);
  fail = false;
  await app.click("刷新");
  await app.click("开启云端同步");
  assert.match(app.text(), /Write refused/);
  assert.equal(app.button("开启云端同步").props.disabled, false);
  assert.equal(app.calls.some((item) => item.command === "load_cloud_sync_folders"), false);
  assert.deepEqual(app.enabledChanges, [false]);
  app.unmount();
});

test("关闭清口令并拒绝迟到读取，失败关闭仍保留实际开启状态", async () => {
  const reading = deferred<Workspace>();
  let fail = true;
  const app = mount((command) => {
    if (command === "read_cloud_sync_snapshot") return reading.promise;
    if (command === "set_cloud_sync_enabled" && fail) return Promise.reject(new Error("Close refused"));
    return undefined;
  });
  await app.settle(); await configure(app);
  await app.click("关闭云端同步");
  assert.match(app.text(), /Close refused/);
  assert.equal(app.button("关闭云端同步").props.disabled, false);
  assert.equal(app.hasSecret("Plain secret 8"), false);
  await configure(app);
  app.nodes("input").find((item) => item.props.type === "radio")!.props.onChange();
  await app.settle();
  const pending = app.button("读取并预览").props.onClick();
  await app.settle(); fail = false;
  await app.click("关闭云端同步");
  assert.equal(app.hasSecret("Plain secret 8"), false);
  assert.equal(app.button("开启云端同步").props.disabled, false);
  reading.resolve(remote); await pending; await app.settle();
  assert.equal(app.imports.length, 0);
  assert.equal(app.nodes("VaultView").length, 0);
  assert.equal(app.enabledChanges.at(-1), false);
  app.unmount();
});

test("关闭OpenBao会卸载表单并拒绝其迟到回调", async () => {
  const app = mount();
  await app.settle(); await app.click("OpenBao"); await app.settle();
  const vault = app.nodes("VaultView")[0];
  assert.equal(vault.props.expectedDirectory, "/data");
  await app.click("关闭云端同步");
  assert.equal(app.nodes("VaultView").length, 0);
  vault.props.onImport(remote, "OpenBao"); vault.props.notify("late notice");
  assert.equal(app.imports.length, 0);
  assert.equal(app.notices.length, 0);
  app.unmount();
});

test("启动只读本地目录与快照，口令设置采用Unicode字符并原文发送，保存只确认本地写入", async () => {
  const app = mount();
  await app.settle();
  assert.deepEqual(app.calls.map((item) => item.command), ["get_data_directory", "load_cloud_sync_enabled", "load_cloud_sync_folders", "list_cloud_sync_snapshots"]);
  const password = "😀中文密码测试好";
  assert.equal(Array.from(password).length, 8);
  await configure(app, password);
  const verification = app.calls.find((item) => item.command === "check_cloud_sync_password")!;
  assert.equal(verification.args.password, password);
  assert.equal(verification.args.expectedDirectory, "/data");
  await app.click("保存快照");
  const saved = app.calls.find((item) => item.command === "save_cloud_sync_snapshot")!;
  assert.equal(saved.args.provider, "icloud");
  assert.equal(saved.args.password, password);
  assert.equal("workspace" in saved.args, false);
  assert.equal(app.imports.length, 0);
  assert.match(app.notices[0], /云端同步由网盘客户端完成/);
  assert(!app.calls.some((item) => /save_preferences|save_vault|oauth|credential/.test(item.command)));
  app.unmount();
  assert.equal(app.hasSecret(password), false);
});

test("短口令、33字符和不一致确认不调用原生验证，主密码由用户输入验证", async () => {
  const app = mount(undefined, true);
  await app.settle();
  await app.click("设置口令");
  assert.equal(app.nodes("input").find((item) => item.props.type === "checkbox")!.props.checked, true);
  app.fillPassword("1234567");
  await app.submitPassword(); await app.settle();
  assert.match(app.text(), /同步口令需为 8–32/);
  app.fillPassword("😀".repeat(33));
  assert.equal(app.nodes("input").some((item) => item.props.type === "password" && item.props.maxLength !== undefined), false);
  await app.submitPassword(); await app.settle();
  assert.match(app.text(), /同步口令需为 8–32/);
  app.fillPassword("12345678", "12345679");
  await app.submitPassword(); await app.settle();
  assert.match(app.text(), /两次输入的同步口令不一致/);
  assert(!app.calls.some((item) => item.command === "check_cloud_sync_password"));
  app.fillPassword("12345678");
  await app.submitPassword(); await app.settle();
  assert.equal(app.calls.find((item) => item.command === "check_cloud_sync_password")!.args.useAppPassword, true);
  app.unmount();
});

test("保存和口令验证的重复提交只发送一次，原生写入失败显示原始错误且保留快照", async () => {
  const verification = deferred<void>();
  const writing = deferred<any>();
  const app = mount((command) => command === "check_cloud_sync_password" ? verification.promise
    : command === "save_cloud_sync_snapshot" ? writing.promise : undefined);
  await app.settle();
  await app.click("设置口令"); app.fillPassword("No duplicate key");
  const check = app.submitPassword();
  const duplicateCheck = app.submitPassword();
  assert.equal(app.calls.filter((item) => item.command === "check_cloud_sync_password").length, 1);
  verification.resolve(); await check; await duplicateCheck; await app.settle();
  const save = app.button("保存快照").props.onClick;
  const pending = save(); const duplicateSave = save();
  await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "save_cloud_sync_snapshot").length, 1);
  writing.reject(new Error("Directory is read only"));
  await pending; await duplicateSave; await app.settle();
  assert.match(app.text(), /Directory is read only/);
  assert.match(app.text(), /existing.tto/);
  assert.equal(app.notices.length, 0);
  app.unmount();
});

test("读取仅打开合并预览，页面失活清口令且忽略迟到的读取结果", async () => {
  const reading = deferred<Workspace>();
  let delay = false;
  const app = mount((command) => command === "read_cloud_sync_snapshot" && delay ? reading.promise : undefined);
  await app.settle(); await configure(app);
  app.nodes("input").find((item) => item.props.type === "radio")!.props.onChange();
  await app.settle(); await app.click("读取并预览");
  assert.strictEqual(app.imports[0].workspace, remote);
  assert(!app.calls.some((item) => item.command === "save_workspace"));
  delay = true;
  const pending = app.button("读取并预览").props.onClick();
  await app.settle();
  app.update({ active: false });
  assert.equal(app.hasSecret("Plain secret 8"), false);
  reading.resolve(remote); await pending; await app.settle();
  assert.equal(app.imports.length, 1);
  app.update({ active: true }); await app.settle();
  assert.match(app.text(), /请先设置同步加密口令/);
  app.unmount();
});

test("锁定和卸载期间的迟到口令验证不能恢复加密口令", async () => {
  for (const boundary of ["lock", "unmount"] as const) {
    const verifying = deferred<void>();
    const app = mount((command) => command === "check_cloud_sync_password" ? verifying.promise : undefined);
    await app.settle();
    await app.click("设置口令"); app.fillPassword("Clear secret on exit");
    const pending = app.submitPassword(); await app.settle();
    if (boundary === "lock") app.update({ available: false }); else app.unmount();
    verifying.resolve(); await pending; await app.settle();
    assert.equal(app.hasStoredPassword("Clear secret on exit"), false, boundary);
    if (boundary === "lock") {
      assert.equal(app.hasSecret("Clear secret on exit"), false);
      app.update({ available: true }); await app.settle();
      assert.match(app.text(), /请先设置同步加密口令/);
      app.unmount();
    }
  }
});

test("页面失活后忽略迟到的保存结果，旧按钮回调不能再次发起写入", async () => {
  const writing = deferred<typeof savedSnapshot>();
  const app = mount((command) => command === "save_cloud_sync_snapshot" ? writing.promise : undefined);
  await app.settle(); await configure(app);
  const save = app.button("保存快照").props.onClick;
  const pending = save();
  await app.settle();
  app.update({ active: false });
  assert.equal(app.hasSecret("Plain secret 8"), false);
  writing.resolve(savedSnapshot); await pending; await app.settle();
  assert.equal(app.notices.length, 0);
  assert.doesNotMatch(app.text(), /new.tto/);
  await save(); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "save_cloud_sync_snapshot").length, 1);
  app.update({ active: true }); await app.settle();
  assert.match(app.text(), /请先设置同步加密口令/);
  app.unmount();
});

test("切换云盘后不展示旧云盘迟到的文件列表", async () => {
  const listing = deferred<typeof initialSnapshot[]>();
  const app = mount((command, args) =>
    command === "list_cloud_sync_snapshots" && args.provider === "icloud"
      ? listing.promise : undefined,
  );
  await app.settle();
  await app.click("Google Drive");
  listing.resolve([{ ...initialSnapshot, name: "stale-icloud.tto" }]);
  await app.settle();
  assert.match(app.text(), /existing.tto/);
  assert.doesNotMatch(app.text(), /stale-icloud.tto/);
  app.unmount();
});

test("切换云盘或选择新目录会清口令；取消目录选择与取消口令更换保留当前口令", async () => {
  let picked: string | null = null;
  const app = mount((command) => command === "pick_cloud_sync_folder" ? Promise.resolve(picked) : undefined);
  await app.settle(); await configure(app);
  await app.click("选择同步文件夹");
  assert.match(app.text(), /已设置，仅当前页面有效/);
  await app.click("更换口令"); await app.click("取消");
  assert.match(app.text(), /已设置，仅当前页面有效/);
  await app.click("Google Drive"); await app.settle();
  assert.equal(app.hasSecret("Plain secret 8"), false);
  const list = app.calls.filter((item) => item.command === "list_cloud_sync_snapshots").at(-1)!;
  assert.equal(list.args.provider, "google");
  await configure(app);
  picked = "/Google/new";
  await app.click("选择同步文件夹");
  assert.equal(app.hasSecret("Plain secret 8"), false);
  await app.click("OpenBao");
  assert.equal(app.nodes("VaultView").length, 1);
  app.update({ active: false });
  assert.equal(app.nodes("VaultView").length, 0);
  app.unmount();
});
