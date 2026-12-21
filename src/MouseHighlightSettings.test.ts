import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { defaultMouseHighlight, type MouseHighlightSettings } from "./mouseHighlight.ts";

type Element = { type: string; props: Record<string, any> };
const compiled = ts.transpileModule(
  readFileSync(new URL("./components/MouseHighlightSettings.tsx", import.meta.url), "utf8"),
  { compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    jsx: ts.JsxEmit.ReactJSX,
    target: ts.ScriptTarget.ES2022,
  } },
).outputText;

function deferred() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

function mount(onSave: (value: MouseHighlightSettings) => Promise<void> = async () => {}) {
  const cells: any[] = [];
  const saved: MouseHighlightSettings[] = [];
  const errors: unknown[] = [];
  let index = 0;
  let dirty = true;
  let mounted = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const props = {
    value: defaultMouseHighlight,
    supported: true,
    disabled: false,
    onSave: async (value: MouseHighlightSettings) => { saved.push(value); await onSave(value); },
    onError: (error: unknown) => { errors.push(error); },
  };
  const hooks = {
    useId: () => "mouse-highlight-title",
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
    useLayoutEffect(effect: () => (() => void) | void, deps: unknown[]) {
      hooks.useEffect(effect, deps);
    },
  };
  const jsx = (type: string, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  runInNewContext(compiled, {
    exports: exported,
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "../I18nContext") return { useI18n: () => ({ t: (key: string) => key }) };
      if (name.endsWith(".css")) return {};
      throw new Error("Unexpected import " + name);
    },
  });
  function render() {
    let loops = 0;
    while (mounted && dirty) {
      assert.ok(++loops < 20, "render loop");
      index = 0; dirty = false; effects = [];
      tree = exported.MouseHighlightSettings(props);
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
    for (let i = 0; i < 14; i++) { await Promise.resolve(); render(); }
  }
  function input(type: string, name?: string) {
    const node = nodes("input").find((item) => item.props.type === type && (name === undefined || item.props.name === name));
    assert.ok(node, type);
    return node;
  }
  render();
  return {
    saved, errors, nodes, input, settle,
    text: () => text(tree),
    change(type: string, value: string | boolean, name?: string) {
      input(type, name).props.onChange({ currentTarget: { value, checked: value } });
      render();
    },
    update(next: Partial<typeof props>) { Object.assign(props, next); dirty = true; render(); },
    unmount() { mounted = false; for (const cell of cells) cell?.cleanup?.(); },
  };
}

test("默认关闭、透明度0.70、大小32pt，修改即保存且没有Save按钮", async () => {
  const app = mount();
  assert.equal(app.input("checkbox").props.checked, false);
  assert.equal(app.input("range", "opacity").props.value, 0.7);
  assert.equal(app.input("range", "size").props.value, 32);
  assert.equal(app.input("range", "size").props.min, 16);
  assert.equal(app.input("range", "size").props.max, 96);
  assert.equal(app.input("range", "size").props.step, 2);
  assert.match(app.text(), /0\.70/);
  assert.equal(app.nodes("form").length, 0);
  assert.equal(app.nodes("button").length, 0);
  app.change("checkbox", true);
  assert.equal(app.saved.length, 1);
  app.change("color", "#aBc123");
  app.change("range", "0.25", "opacity");
  app.change("range", "56", "size");
  await app.settle();
  assert.equal(app.saved.length, 2);
  assert.equal(JSON.stringify(app.saved[1]), JSON.stringify({
    ...defaultMouseHighlight, enabled: true, color: "#aBc123", opacity: 0.25, size: 56,
  }));
  app.update({ value: app.saved[1] });
  await app.settle();
  assert.match(app.text(), /已保存/);
  app.unmount();
});

test("滑块保存逐个串行并合并中间值，旧回执不覆盖末值，保存时控件可继续调整", async () => {
  const first = deferred();
  const second = deferred();
  let active = 0, peak = 0, attempt = 0;
  const app = mount(async () => {
    peak = Math.max(peak, ++active);
    try {
      if (++attempt === 1) await first.promise;
      else if (attempt === 2) await second.promise;
    } finally { active--; }
  });
  app.change("range", "0.45", "opacity");
  app.change("range", "0.50", "opacity");
  app.change("range", "0.55", "opacity");
  app.change("range", "0.60", "opacity");
  app.change("range", "64", "size");
  app.change("color", "#abcd12");
  assert.equal(app.saved.length, 1);
  assert.match(app.text(), /保存中/);
  assert.equal(app.input("checkbox").props.disabled, false);
  assert.equal(app.nodes("fieldset")[0].props.disabled, false);
  app.update({ value: app.saved[0] });
  assert.equal(app.input("range", "opacity").props.value, 0.6);
  assert.equal(app.input("range", "size").props.value, 64);
  assert.equal(app.input("color").props.value, "#abcd12");
  first.resolve();
  await app.settle();
  assert.equal(app.saved.length, 2);
  assert.equal(JSON.stringify(app.saved[1]), JSON.stringify({
    ...defaultMouseHighlight, color: "#abcd12", opacity: 0.6, size: 64,
  }));
  second.reject(new Error("Preference file is read only"));
  await app.settle();
  assert.match(app.text(), /Preference file is read only/);
  assert.equal(app.errors.length, 0);
  assert.equal(app.input("range", "opacity").props.value, 0.6);
  assert.equal(app.input("range", "size").props.value, 64);
  app.change("range", "0.65", "opacity");
  await app.settle();
  assert.equal(app.saved.length, 3);
  assert.match(app.text(), /已保存/);
  assert.doesNotMatch(app.text(), /Preference file is read only/);
  assert.equal(peak, 1);
  app.unmount();
});

test("非法颜色、透明度和大小不调用保存，尺寸边界和旧数据默认值正确", async () => {
  for (const [type, value, name, message] of [
    ["color", "url(secret)", undefined, /颜色需为 #RRGGBB/],
    ["color", "#12345678", undefined, /颜色需为 #RRGGBB/],
    ["range", "1.01", "opacity", /颜色需为 #RRGGBB/],
    ["range", "NaN", "opacity", /颜色需为 #RRGGBB/],
    ["range", "15", "size", /高亮大小需为/],
    ["range", "97", "size", /高亮大小需为/],
    ["range", "16.5", "size", /高亮大小需为/],
    ["range", "NaN", "size", /高亮大小需为/],
  ] as const) {
    const app = mount();
    app.change(type, value, name);
    await app.settle();
    assert.match(app.text(), message);
    assert.equal(app.saved.length, 0);
    app.unmount();
  }
  const app = mount();
  const legacy = { enabled: false, color: "#abC123", opacity: 0.7 };
  app.update({ value: legacy });
  assert.equal(app.input("range", "size").props.value, 32);
  app.change("range", "0.3", "opacity");
  await app.settle();
  assert.equal("size" in app.saved[0], false);
  for (const size of [16, 96]) {
    app.change("range", String(size), "size");
    await app.settle();
    assert.equal(app.saved.at(-1)!.size, size);
  }
  app.unmount();
});

test("外部锁定或全桌面能力不可用时，所有控件禁用且修改不会保存", async () => {
  for (const next of [{ disabled: true }, { supported: false }]) {
    const app = mount();
    assert.match(app.text(), /整个桌面.*切换应用/);
    app.update(next);
    if ("supported" in next) assert.match(app.text(), /仅支持 macOS 全桌面鼠标高亮/);
    assert.equal(app.input("checkbox").props.disabled, true);
    assert.equal(app.nodes("fieldset")[0].props.disabled, true);
    app.change("checkbox", true);
    app.change("color", "#abcdef");
    app.change("range", "0.25", "opacity");
    app.change("range", "64", "size");
    await app.settle();
    assert.equal(app.input("color").props.value, defaultMouseHighlight.color);
    assert.equal(app.input("range", "opacity").props.value, 0.7);
    assert.equal(app.input("range", "size").props.value, 32);
    assert.equal(app.saved.length, 0);
    app.unmount();
  }
});

test("关闭设置页后继续保存排队的最后设置，迟到成功或失败不再写入UI状态", async () => {
  for (const fail of [false, true]) {
    const pending = deferred();
    let attempt = 0;
    const app = mount(async () => {
      if (++attempt === 1) await pending.promise;
    });
    app.change("checkbox", true);
    app.change("range", "0.4", "opacity");
    app.change("range", "72", "size");
    app.change("range", "0.6", "opacity");
    assert.equal(app.saved.length, 1);
    app.unmount();
    if (fail) pending.reject(new Error("Old directory closed")); else pending.resolve();
    await app.settle();
    assert.equal(app.saved.length, 2);
    assert.equal(app.errors.length, fail ? 1 : 0);
    assert.equal(JSON.stringify(app.saved[1]), JSON.stringify({
      ...defaultMouseHighlight, enabled: true, opacity: 0.6, size: 72,
    }));
  }
});

test("关闭设置页后末项保存失败仅向最新全局回调报告一次", async () => {
  const first = deferred();
  const failure = new Error("Last preference write failed");
  let attempt = 0;
  const app = mount(async () => {
    if (++attempt === 1) await first.promise;
    else throw failure;
  });
  app.change("range", "0.45", "opacity");
  app.change("range", "72", "size");
  const reported: unknown[] = [];
  app.update({ onError: error => { reported.push(error); } });
  app.unmount();
  first.resolve();
  await app.settle();
  assert.equal(app.saved.length, 2);
  assert.equal(app.saved[1].size, 72);
  assert.equal(reported.length, 1);
  assert.equal(reported[0], failure);
  assert.equal(app.errors.length, 0);
  await app.settle();
  assert.equal(reported.length, 1);
});
