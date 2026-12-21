import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { detectPlatform } from "./platform.ts";
import { newHost } from "./types.ts";
import type { Credential, Host } from "./types.ts";

type Element = { type: string; props: Record<string, any> };
const compiled = ts.transpileModule(
  readFileSync(new URL("./components/DeviceTransferDialog.tsx", import.meta.url), "utf8")
    .replaceAll("import.meta.env.TAURI_ENV_PLATFORM", "globalThis.testTarget"),
  { compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    jsx: ts.JsxEmit.ReactJSX,
    target: ts.ScriptTarget.ES2022,
  } },
).outputText;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

const response = { id: "native-session", qrDataUrl: "data:test", expiresAt: Date.now() + 180_000, hostCount: 1, credentialCount: 0 };

function mount(
  target = "darwin",
  override: (command: string, args: any) => Promise<any> | undefined = () => undefined,
  readCredentials?: () => Promise<Credential[]>,
) {
  const calls: { command: string; args: any }[] = [];
  const errors: unknown[] = [];
  const cells: any[] = [];
  const timers = new Map<number, () => void>();
  let clock = Date.now();
  class TestDate extends Date { static now() { return clock; } }
  let nextTimer = 0;
  let credentialLoads = 0;
  let index = 0;
  let dirty = true;
  let mounted = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const hooks = {
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = typeof initial === "function" ? initial() : initial;
      return [cells[slot], (next: any) => {
        assert.ok(mounted, "state updated after unmount");
        const value = typeof next === "function" ? next(cells[slot]) : next;
        if (!Object.is(cells[slot], value)) { cells[slot] = value; dirty = true; }
      }];
    },
    useRef(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: initial };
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
  };
  const jsx = (type: string, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  runInNewContext(compiled, {
    exports: exported,
    testTarget: target,
    navigator: { platform: "MacIntel", userAgent: "", maxTouchPoints: 0 },
    Date: TestDate,
    setInterval: (callback: () => void) => { const id = ++nextTimer; timers.set(id, callback); return id; },
    clearInterval: (id: number) => timers.delete(id),
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "@tauri-apps/api/core") return {
        isTauri: () => true,
        Channel: class { onmessage: ((value: any) => void) | undefined; },
        invoke: async (command: string, args: any) => {
          calls.push({ command, args });
          const pending = override(command, args);
          if (pending !== undefined) return pending;
          if (command === "get_transfer_addresses") return [{ name: "en0", address: "10.0.0.2" }];
          if (command === "get_data_directory") return { directory: "/data" };
          if (command === "start_device_transfer") return response;
          if (command === "cancel_device_transfer" || command === "approve_device_transfer" || command === "open_local_network_settings") return;
          throw new Error("Unexpected command " + command);
        },
      };
      if (name === "../platform") return { detectPlatform };
      if (name === "lucide-react") return new Proxy({}, { get: (_, key) => String(key) });
      if (name === "../I18nContext") return { useI18n: () => ({
        t: (key: string, values: Record<string, unknown> = {}) => key.replace(/\{(\w+)\}/g, (_, field: string) => String(values[field])),
      }) };
      if (name === "./ChoiceField") return { ChoiceField: "ChoiceField" };
      if (name === "./Modal") return { Modal: "Modal" };
      if (name === "./LighthouseLoader") return { LighthouseLoader: "LighthouseLoader" };
      if (name.endsWith(".css")) return {};
      throw new Error("Unexpected import " + name);
    },
  });
  const host = { ...newHost(), id: "selected-host", name: "Chosen host", hostname: "192.0.2.10", username: "root" };
  const props = {
    hosts: [host], initialHostIds: [host.id], credentials: [] as Credential[], credentialError: "",
    onLoadCredentials: async (): Promise<Credential[]> => { credentialLoads++; return readCredentials === undefined ? props.credentials : readCredentials(); },
    onClose() {}, onError: (error: unknown) => errors.push(error),
  };
  function render() {
    let loops = 0;
    while (mounted && dirty) {
      assert.ok(++loops < 20, "render loop");
      index = 0; dirty = false; effects = [];
      tree = exported.DeviceTransferDialog(props);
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
    for (let i = 0; i < 20; i++) { await Promise.resolve(); render(); }
  }
  function choice(label: string) {
    const node = nodes("ChoiceField").find((item) => item.props.label === label);
    assert.ok(node, label);
    return node;
  }
  function button(label: string) {
    const node = nodes("button").find((item) => text(item) === label);
    assert.ok(node, label);
    return node;
  }
  render();
  return {
    calls, errors, nodes, choice, button, settle, timers,
    text: () => text(tree),
    credentialLoads: () => credentialLoads,
    checkbox(label: string) {
      const node = nodes("label").find((item) => {
        const caption = item.props.children.find((child: Element) => child.type === "span");
        return Array.isArray(caption.props.children)
          ? text(caption.props.children[0]) === label : text(caption) === label;
      });
      assert.ok(node, label);
      const input = node.props.children.find((item: Element) => item.type === "input");
      assert.ok(input, label);
      return input;
    },
    setRecords(hosts: Host[], credentials: Credential[] = []) {
      props.hosts = hosts;
      props.credentials = credentials;
      dirty = true;
      render();
    },
    selectionButton(list: string) {
      const node = nodes("button").find((item) => String(item.props["aria-label"]).startsWith(`${list}：`));
      assert.ok(node, list);
      return node;
    },
    changeTransport(value: string) { choice("传输方式").props.onChange(value); render(); },
    async generate() { button("生成配对二维码").props.onClick(); await settle(); },
    status(value: any, position = 0) {
      const call = calls.filter((item) => item.command === "start_device_transfer")[position];
      assert.ok(call); call.args.status.onmessage(value); render();
    },
    async tick(milliseconds: number) {
      clock += milliseconds;
      for (const callback of [...timers.values()]) callback();
      await settle();
    },
    unmount() { for (const cell of cells) cell?.cleanup?.(); mounted = false; },
  };
}

test("全选主机和普通读取凭据不会自动选择关联秘密，未明确处理关联凭据时不启动传输", async () => {
  const hosts = [
    { ...newHost(), id: "selected-host", name: "Password host", credentialId: "password" },
    { ...newHost(), id: "key-host", name: "Key host", credentialId: "saved-key" },
  ];
  const app = mount();
  app.setRecords(hosts, [
    { id: "password", name: "Password", kind: "password", username: "root" },
    { id: "saved-key", name: "Saved key", kind: "sshKey", username: "", identityFile: "", storedPrivateKey: true },
  ]);
  app.selectionButton("主机").props.onClick(); await app.settle();
  assert.equal(app.credentialLoads(), 0);
  assert.match(app.text(), /已选 2 台主机、0 个凭据/);
  await app.generate();
  assert.match(app.text(), /请勾选关联凭据/);
  assert.equal(app.calls.length, 0);
  app.button("选择要传输的凭据").props.onClick(); await app.settle();
  assert.equal(app.credentialLoads(), 1);
  assert.equal(app.checkbox("Password").props.checked, false);
  assert.equal(app.checkbox("Saved key").props.checked, false);
  await app.generate();
  assert.equal(app.calls.length, 0);
  app.unmount();
});

test("一次勾选关联凭据使用返回的原始元数据，不依赖加载后尚未更新的 props", async () => {
  const records: Credential[] = [{ id: "password", name: "Login", kind: "password", username: "root" }];
  const app = mount("darwin", () => undefined, async () => records);
  app.setRecords([{ ...newHost(), id: "selected-host", name: "Linked host", credentialId: "password" }]);
  assert.equal(app.credentialLoads(), 0);
  app.button("勾选关联凭据").props.onClick(); await app.settle();
  assert.equal(app.credentialLoads(), 1);
  assert.match(app.text(), /已选 1 台主机、1 个凭据/);
  await app.generate();
  const args = app.calls.find((item) => item.command === "start_device_transfer")!.args;
  assert.equal(JSON.stringify(args.hostIds), '["selected-host"]');
  assert.equal(JSON.stringify(args.credentialIds), '["password"]');
  app.unmount(); await app.settle();
});

test("关联选择保留手动选中的无关凭据，只选择密码和已保存私钥，缺失与文件引用须明确不传", async () => {
  const hosts = [
    { ...newHost(), id: "selected-host", name: "Password host", credentialId: "password" },
    { ...newHost(), id: "key-host", name: "Key host", credentialId: "saved-key" },
    { ...newHost(), id: "file-host", name: "File host", credentialId: "file-key" },
    { ...newHost(), id: "missing-host", name: "Missing host", credentialId: "missing" },
  ];
  const app = mount();
  app.setRecords(hosts, [
    { id: "unrelated", name: "Unrelated", kind: "password", username: "admin" },
    { id: "password", name: "Password", kind: "password", username: "root" },
    { id: "saved-key", name: "Saved key", kind: "sshKey", username: "", identityFile: "", storedPrivateKey: true },
    { id: "file-key", name: "File reference", kind: "sshKey", username: "", identityFile: "/private/key" },
  ]);
  app.selectionButton("主机").props.onClick(); await app.settle();
  app.button("选择要传输的凭据").props.onClick(); await app.settle();
  app.checkbox("Unrelated").props.onChange({ target: { checked: true } }); await app.settle();
  app.button("勾选关联凭据").props.onClick(); await app.settle();
  assert.equal(app.checkbox("File reference").props.checked, false);
  assert.equal(app.checkbox("File reference").props.disabled, true);
  assert.match(app.text(), /File host（File reference）.*Missing host/);
  assert.match(app.text(), /已选 4 台主机、3 个凭据/);
  await app.generate();
  assert.equal(app.calls.length, 0);
  app.checkbox("不传未勾选的关联凭据").props.onChange({ target: { checked: true } }); await app.settle();
  await app.generate();
  const args = app.calls.find((item) => item.command === "start_device_transfer")!.args;
  assert.equal(JSON.stringify(args.hostIds), JSON.stringify(hosts.map((host) => host.id)));
  assert.equal(JSON.stringify(args.credentialIds), '["unrelated","password","saved-key"]');
  assert.equal("omitAssociatedCredentials" in args, false);
  app.unmount(); await app.settle();
});

test("关联选择后允许手动取消；每次主机或凭据变更都会清除不传确认", async () => {
  const app = mount();
  app.setRecords([{ ...newHost(), id: "selected-host", name: "Linked host", credentialId: "password" }], [
    { id: "password", name: "Password", kind: "password", username: "root" },
    { id: "other", name: "Other", kind: "password", username: "user" },
  ]);
  app.button("勾选关联凭据").props.onClick(); await app.settle();
  assert.equal(app.checkbox("Password").props.checked, true);
  app.checkbox("Password").props.onChange({ target: { checked: false } }); await app.settle();
  await app.generate(); assert.equal(app.calls.length, 0);
  app.checkbox("不传未勾选的关联凭据").props.onChange({ target: { checked: true } }); await app.settle();
  app.checkbox("Other").props.onChange({ target: { checked: true } }); await app.settle();
  assert.equal(app.checkbox("不传未勾选的关联凭据").props.checked, false);
  app.checkbox("不传未勾选的关联凭据").props.onChange({ target: { checked: true } }); await app.settle();
  app.checkbox("Linked host").props.onChange({ target: { checked: false } }); await app.settle();
  app.checkbox("Linked host").props.onChange({ target: { checked: true } }); await app.settle();
  assert.equal(app.checkbox("不传未勾选的关联凭据").props.checked, false);
  app.checkbox("不传未勾选的关联凭据").props.onChange({ target: { checked: true } }); await app.settle();
  await app.generate();
  const args = app.calls.find((item) => item.command === "start_device_transfer")!.args;
  assert.equal(JSON.stringify(args.credentialIds), '["other"]');
  app.unmount(); await app.settle();
});

test("读取关联元数据失败或目录已切换时明确报错，不选择凭据或启动传输", async () => {
  for (const message of ["credential provider unavailable", "数据目录已切换，请重新选择传输内容。"]) {
    const app = mount("darwin", () => undefined, async () => { throw new Error(message); });
    app.setRecords([{ ...newHost(), id: "selected-host", name: "Linked", credentialId: "password" }]);
    app.button("勾选关联凭据").props.onClick(); await app.settle();
    assert.ok(app.text().includes(message));
    assert.match(app.text(), /已选 1 台主机、0 个凭据/);
    assert.equal(app.button("勾选关联凭据").props.disabled, false);
    await app.generate(); assert.equal(app.calls.length, 0);
    app.unmount();
  }
});

test("关联元数据加载期间选择改变会废弃旧关联选择，关闭后返回也不更新状态", async () => {
  const records = deferred<Credential[]>();
  const hosts = [
    { ...newHost(), id: "selected-host", name: "First", credentialId: "first" },
    { ...newHost(), id: "second-host", name: "Second", credentialId: "second" },
  ];
  const app = mount("darwin", () => undefined, () => records.promise);
  app.setRecords(hosts);
  app.button("勾选关联凭据").props.onClick(); await app.settle();
  assert.equal(app.button("生成配对二维码").props.disabled, true);
  app.selectionButton("主机").props.onClick(); await app.settle();
  records.resolve([
    { id: "first", name: "First credential", kind: "password", username: "root" },
    { id: "second", name: "Second credential", kind: "password", username: "root" },
  ]); await app.settle();
  assert.match(app.text(), /选择已改变/);
  assert.match(app.text(), /已选 2 台主机、0 个凭据/);
  app.button("勾选关联凭据").props.onClick(); await app.settle();
  assert.match(app.text(), /已选 2 台主机、2 个凭据/);
  app.unmount();

  const late = deferred<Credential[]>();
  const closed = mount("darwin", () => undefined, () => late.promise);
  closed.setRecords(hosts);
  closed.button("勾选关联凭据").props.onClick(); await closed.settle();
  closed.unmount(); late.resolve([]); await closed.settle();
  assert.equal(closed.calls.length, 0);
  assert.equal(closed.errors.length, 0);
});

test("主机全选支持部分选择、逐项取消和整批发送，选择不会读取凭据", async () => {
  const app = mount();
  const hosts = ["selected-host", "host-two", "host-three"].map((id) => ({ ...newHost(), id, name: id }));
  app.setRecords(hosts);
  assert.equal(app.selectionButton("主机").props["aria-label"], "主机：全选");
  app.selectionButton("主机").props.onClick(); await app.settle();
  assert.equal(app.selectionButton("主机").props["aria-label"], "主机：取消全选");
  app.nodes("input")[1].props.onChange({ target: { checked: false } }); await app.settle();
  assert.equal(app.selectionButton("主机").props["aria-label"], "主机：全选");
  app.selectionButton("主机").props.onClick(); await app.settle();
  assert.equal(app.credentialLoads(), 0);
  assert.equal(app.calls.length, 0);
  await app.generate();
  const call = app.calls.find((item) => item.command === "start_device_transfer");
  assert.ok(call);
  assert.equal(JSON.stringify(call.args.hostIds), JSON.stringify(hosts.map((host) => host.id)));
  assert.equal(JSON.stringify(call.args.credentialIds), "[]");
  app.unmount(); await app.settle();
});

test("凭据全选保持显式加载，排除文件引用私钥，取消全选不改变主机选择", async () => {
  const app = mount();
  app.setRecords([{ ...newHost(), id: "selected-host" }], [
    { id: "password", name: "Password", kind: "password", username: "root" },
    { id: "stored-key", name: "Stored key", kind: "sshKey", username: "", storedPrivateKey: true, identityFile: "" },
    { id: "file-key", name: "File key", kind: "sshKey", username: "", identityFile: "/private/key" },
  ]);
  assert.equal(app.credentialLoads(), 0);
  assert.equal(app.nodes("button").some((item) => String(item.props["aria-label"]).startsWith("凭据库：")), false);
  app.button("选择要传输的凭据").props.onClick(); await app.settle();
  app.selectionButton("凭据库").props.onClick(); await app.settle();
  assert.equal(app.selectionButton("凭据库").props["aria-label"], "凭据库：取消全选");
  const fileKey = app.nodes("input").at(-1)!;
  assert.equal(fileKey.props.disabled, true);
  assert.equal(fileKey.props.checked, false);
  assert.match(app.text(), /已选 1 台主机、2 个凭据/);
  app.selectionButton("凭据库").props.onClick(); await app.settle();
  assert.match(app.text(), /已选 1 台主机、0 个凭据/);
  app.selectionButton("凭据库").props.onClick(); await app.settle();
  await app.generate();
  const call = app.calls.find((item) => item.command === "start_device_transfer");
  assert.ok(call);
  assert.equal(JSON.stringify(call.args.credentialIds), '["password","stored-key"]');
  assert.equal(app.credentialLoads(), 1);
  app.unmount(); await app.settle();
});

test("全选按钮在空列表禁用，准备期间旧按钮回调不能更改已提交选择", async () => {
  const start = deferred<typeof response>();
  const app = mount("darwin", (command) => command === "start_device_transfer" ? start.promise : undefined);
  app.setRecords([]);
  assert.equal(app.selectionButton("主机").props.disabled, true);
  app.setRecords([newHost(), { ...newHost(), id: "selected-host" }]);
  const select = app.selectionButton("主机");
  await app.generate();
  assert.equal(app.selectionButton("主机").props.disabled, true);
  select.props.onClick(); await app.settle();
  assert.match(app.text(), /已选 1 台主机、0 个凭据/);
  app.button("取消准备").props.onClick(); await app.settle();
  assert.equal(app.selectionButton("主机").props.disabled, false);
  assert.equal(app.selectionButton("主机").props["aria-label"], "主机：全选");
  app.unmount(); start.resolve(response); await app.settle();
});

test("Mac 默认附近直连，打开弹窗不枚举局域网、不启动传输或读取凭据", async () => {
  const app = mount(); await app.settle();
  assert.equal(app.choice("传输方式").props.value, "applePeer");
  assert.equal(app.nodes("ChoiceField").some((node) => node.props.label === "局域网地址"), false);
  assert.equal(app.calls.length, 0);
  assert.equal(app.credentialLoads(), 0);
  await app.generate();
  assert.deepEqual(app.calls.map((item) => item.command), ["get_data_directory", "start_device_transfer"]);
  const args = app.calls[1].args;
  assert.equal(args.transport, "applePeer"); assert.equal(args.address, "");
  assert.equal(args.expectedDirectory, "/data");
  assert.equal(JSON.stringify(args.hostIds), '["selected-host"]');
  app.unmount(); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 1);
  assert.equal(app.timers.size, 0);
});

test("Windows 仅提供局域网方式，保留实际选中地址和原主机选择", async () => {
  const app = mount("windows"); await app.settle();
  assert.equal(app.nodes("ChoiceField").some((node) => node.props.label === "传输方式"), false);
  assert.equal(app.choice("局域网地址").props.value, "10.0.0.2");
  await app.generate();
  const args = app.calls.find((item) => item.command === "start_device_transfer")!.args;
  assert.equal(args.transport, "lan"); assert.equal(args.address, "10.0.0.2");
  app.unmount(); await app.settle();
});

test("显式切换局域网才枚举地址，迟到结果不能污染已切回的附近模式", async () => {
  const read = deferred<{ name: string; address: string }[]>();
  const app = mount("darwin", (command) => command === "get_transfer_addresses" ? read.promise : undefined);
  app.changeTransport("lan");
  assert.equal(app.calls.length, 1);
  assert.equal(app.choice("局域网地址").props.disabled, true);
  app.changeTransport("applePeer");
  assert.equal(app.button("生成配对二维码").props.disabled, false);
  read.resolve([{ name: "late", address: "10.0.0.99" }]); await app.settle();
  assert.equal(app.nodes("ChoiceField").some((node) => node.props.label === "局域网地址"), false);
  await app.generate();
  const args = app.calls.find((item) => item.command === "start_device_transfer")!.args;
  assert.equal(args.transport, "applePeer"); assert.equal(args.address, "");
  app.unmount(); await app.settle();
});

test("附近连接失败直接显示错误，不改成局域网或重试认证", async () => {
  const app = mount("darwin", (command) => command === "start_device_transfer"
    ? Promise.reject(new Error("Local network permission denied")) : undefined);
  await app.generate();
  assert.match(app.text(), /Local network permission denied/);
  assert.equal(app.choice("传输方式").props.value, "applePeer");
  assert.equal(app.calls.filter((item) => item.command === "start_device_transfer").length, 1);
  assert.equal(app.calls.some((item) => item.command === "get_transfer_addresses"), false);
  assert.match(app.text(), /macOS 可能不会再次提示/);
  app.button("打开 macOS 系统设置").props.onClick(); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "open_local_network_settings").length, 1);
  assert.equal(app.calls.filter((item) => item.command === "start_device_transfer").length, 1);
  app.unmount();
});

test("取消未完成的原生准备后保留选择，显式重试不会被旧完成回调解锁或替换二维码", async () => {
  const first = deferred<typeof response>();
  const second = deferred<typeof response>();
  let starts = 0;
  const app = mount("darwin", (command) => command === "start_device_transfer"
    ? (++starts === 1 ? first.promise : second.promise) : undefined);
  await app.generate();
  app.status({ id: "preparing-first", state: "waitingForPhone" });
  assert.match(app.text(), /正在准备配对二维码/);
  assert.match(app.text(), /准备将在 180 秒后停止/);
  assert.equal(app.choice("传输方式").props.disabled, true);
  app.button("取消准备").props.onClick(); await app.settle();
  assert.equal(app.choice("传输方式").props.disabled, false);
  assert.equal(app.nodes("input")[0].props.checked, true);
  assert.equal(app.calls.find((item) => item.command === "cancel_device_transfer")!.args.id, "preparing-first");
  await app.generate();
  app.status({ id: "preparing-second", state: "waitingForPhone" }, 1);
  first.resolve({ ...response, id: "preparing-first" }); await app.settle();
  app.status({ id: "preparing-first", state: "failed", error: "old error" });
  assert.equal(app.choice("传输方式").props.disabled, true);
  assert.equal(app.text().includes("old error"), false);
  assert.equal(app.nodes("img").length, 0);
  second.resolve({ ...response, id: "preparing-second", qrDataUrl: "data:second" }); await app.settle();
  assert.equal(app.nodes("img")[0].props.src, "data:second");
  assert.equal(app.calls.filter((item) => item.command === "start_device_transfer").length, 2);
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer" && item.args.id === "preparing-first").length, 1);
  assert.equal(app.errors.length, 0);
  app.unmount(); await app.settle();
});

test("准备期间收到原生终态立即恢复操作，未完成的 start 不阻塞新请求或覆盖新错误", async () => {
  for (const state of ["failed", "cancelled", "expired"]) {
    const first = deferred<typeof response>();
    const second = deferred<typeof response>();
    let starts = 0;
    const app = mount("darwin", (command) => command === "start_device_transfer"
      ? (++starts === 1 ? first.promise : second.promise) : undefined);
    await app.generate();
    app.status({ id: "ended-first", state, ...(state === "failed" ? { error: "PolicyDenied" } : {}) });
    assert.equal(app.choice("传输方式").props.disabled, false);
    assert.equal(app.timers.size, 0);
    if (state === "failed") assert.match(app.text(), /PolicyDenied/);
    await app.generate();
    app.status({ id: "retry-second", state: "waitingForPhone" }, 1);
    if (state === "failed") first.resolve({ ...response, id: "ended-first" });
    else first.reject(new Error("old native request ended"));
    await app.settle();
    assert.equal(app.choice("传输方式").props.disabled, true);
    assert.equal(app.text().includes("old native request ended"), false);
    second.resolve({ ...response, id: "retry-second" }); await app.settle();
    assert.equal(app.nodes("img").length, 1);
    assert.equal(app.errors.length, 0);
    app.unmount(); await app.settle();
  }
});

test("取消准备时尚无原生 ID，迟到的初始状态取消旧任务且不重新锁住表单", async () => {
  const start = deferred<typeof response>();
  const app = mount("darwin", (command) => command === "start_device_transfer" ? start.promise : undefined);
  await app.generate();
  app.button("取消准备").props.onClick(); await app.settle();
  assert.equal(app.choice("传输方式").props.disabled, false);
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 0);
  app.status({ id: response.id, state: "waitingForPhone" }); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 1);
  assert.equal(app.choice("传输方式").props.disabled, false);
  assert.equal(app.nodes("input")[0].props.checked, true);
  start.reject(new Error("native preparation cancelled")); await app.settle();
  assert.equal(app.text().includes("native preparation cancelled"), false);
  assert.equal(app.errors.length, 0);
  app.unmount();
});

test("准备截止时间取消原生任务并恢复选择，不自动重试或切换传输方式", async () => {
  const start = deferred<typeof response>();
  const app = mount("darwin", (command) => command === "start_device_transfer" ? start.promise : undefined);
  await app.generate();
  app.status({ id: response.id, state: "waitingForPhone" });
  await app.tick(180_000);
  assert.match(app.text(), /二维码准备超时/);
  assert.equal(app.choice("传输方式").props.disabled, false);
  assert.equal(app.choice("传输方式").props.value, "applePeer");
  assert.equal(app.timers.size, 0);
  assert.equal(app.calls.filter((item) => item.command === "start_device_transfer").length, 1);
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 1);
  start.resolve(response); await app.settle();
  assert.equal(app.nodes("img").length, 0);
  app.unmount();
});

test("同步提交锁阻止生成期间的旧模式回调和重复生成", async () => {
  const directory = deferred<{ directory: string }>();
  const app = mount("darwin", (command) => command === "get_data_directory" ? directory.promise : undefined);
  const transport = app.choice("传输方式");
  const generate = app.button("生成配对二维码");
  generate.props.onClick();
  transport.props.onChange("lan");
  generate.props.onClick();
  await app.settle();
  assert.equal(app.choice("传输方式").props.value, "applePeer");
  assert.equal(app.calls.length, 1);
  directory.resolve({ directory: "/data" }); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "start_device_transfer").length, 1);
  assert.equal(app.calls.some((item) => item.command === "get_transfer_addresses"), false);
  app.unmount(); await app.settle();
});

test("生成期间的原生会话 ID 可取消，关闭后迟到的状态和结果不会重复取消或更新界面", async () => {
  const start = deferred<typeof response>();
  const app = mount("darwin", (command) => command === "start_device_transfer" ? start.promise : undefined);
  await app.generate();
  app.status({ id: response.id, state: "waitingForPhone" });
  assert.equal(app.choice("传输方式").props.disabled, true);
  app.unmount();
  app.status({ id: response.id, state: "waitingForPhone" });
  start.resolve(response); await app.settle();
  const cancels = app.calls.filter((item) => item.command === "cancel_device_transfer");
  assert.equal(cancels.length, 1); assert.equal(cancels[0].args.id, response.id);
  assert.equal(app.errors.length, 0);
});

test("关闭时尚未收到会话 ID，迟到的初始状态仍能取消原生准备任务", async () => {
  const start = deferred<typeof response>();
  const app = mount("darwin", (command) => command === "start_device_transfer" ? start.promise : undefined);
  await app.generate(); app.unmount();
  app.status({ id: response.id, state: "waitingForPhone" });
  start.resolve(response); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 1);
  assert.equal(app.errors.length, 0);
});

test("取消原生准备失败只报告一次，迟到状态和返回值不会重复请求或吞掉错误", async () => {
  const start = deferred<typeof response>();
  const app = mount("darwin", (command) => {
    if (command === "start_device_transfer") return start.promise;
    if (command === "cancel_device_transfer") return Promise.reject(new Error("native cancellation failed"));
    return undefined;
  });
  await app.generate(); app.unmount();
  app.status({ id: response.id, state: "waitingForPhone" });
  app.status({ id: response.id, state: "waitingForPhone" });
  start.resolve(response); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 1);
  assert.equal(app.errors.length, 1);
  assert.match(String(app.errors[0]), /native cancellation failed/);
});

test("发送完成状态仍等待导入回执，只有 imported 才显示手机已确认", async () => {
  const app = mount(); await app.generate();
  app.status({ id: response.id, state: "awaitingImport" });
  assert.match(app.text(), /已发送，等待手机确认导入/);
  assert.doesNotMatch(app.text(), /手机已确认导入/);
  app.status({ id: response.id, state: "imported" });
  assert.match(app.text(), /手机已确认导入/);
  app.unmount(); await app.settle();
  assert.equal(app.calls.filter((item) => item.command === "cancel_device_transfer").length, 0);
});
