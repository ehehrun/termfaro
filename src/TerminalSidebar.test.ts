import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { newHost, type Snippet } from "./types.ts";
import { snippetAppliesToHost, visibleSnippets } from "./snippets.ts";
import { isImeKeyEvent } from "./terminalKeyboard.ts";
import type { Session } from "./sessionTypes";

type Props = Parameters<typeof import("./components/TerminalSidebar").TerminalSidebar>[0];
type Element = { type: any; props: Record<string, any> };
const session: Session = {
  key: "terminal", title: "Terminal", request: { kind: "ssh", host: newHost() },
  directoryRevision: 1, history: [], historySupported: false, status: "running",
};
const snippet: Snippet = {
  id: "one", name: "A", command: "printf '%s' '原文  value'", group: "",
};

// Run the actual component handlers with hook state, without a browser or terminal mock.
function mount(options: { match?: boolean; writeText?: (value: string) => Promise<void> } = {}) {
  const cells: any[] = [];
  let cursor = 0;
  let dirty = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const searches: { query: string; previous: boolean; remember: boolean }[] = [];
  const inserts: { id: string; execute: boolean }[] = [];
  const copies: string[] = [];
  const deleted: string[][] = [];
  let cleared = 0;
  let focuses = 0;
  let insertResult: () => Promise<void> = async () => {};
  const hooks = {
    useId: () => "sidebar-test",
    useState(initial: any) {
      const slot = cursor++;
      if (!(slot in cells)) cells[slot] = typeof initial === "function" ? initial() : initial;
      return [cells[slot], (update: any) => {
        const value = typeof update === "function" ? update(cells[slot]) : update;
        if (!Object.is(cells[slot], value)) { cells[slot] = value; dirty = true; }
      }];
    },
    useRef(initial: any) {
      const slot = cursor++;
      if (!(slot in cells)) cells[slot] = { current: initial };
      return cells[slot];
    },
    useMemo(create: () => unknown, deps: unknown[]) {
      const slot = cursor++;
      if (!(slot in cells) || deps.some((value, index) => !Object.is(value, cells[slot].deps[index])))
        cells[slot] = { deps, value: create() };
      return cells[slot].value;
    },
    useLayoutEffect(effect: () => void, deps: unknown[]) {
      const slot = cursor++;
      if (!(slot in cells) || deps.some((value, index) => !Object.is(value, cells[slot][index]))) {
        cells[slot] = deps;
        effects.push(effect);
      }
    },
  };
  const jsx = (type: any, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  const source = ts.transpileModule(
    readFileSync(new URL("./components/TerminalSidebar.tsx", import.meta.url), "utf8"),
    { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX } },
  ).outputText;
  runInNewContext(source, {
    exports: exported,
    navigator: { clipboard: { writeText(value: string) {
      copies.push(value);
      return options.writeText === undefined ? Promise.resolve() : options.writeText(value);
    } } },
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "lucide-react") return new Proxy({}, { get: (_, key) => String(key) });
      if (name === "../I18nContext") return { useI18n: () => ({
        language: "en", t: (key: string, values: Record<string, string> = {}) =>
          key.replace(/\{(\w+)\}/g, (_, field: string) => values[field]),
      }) };
      if (name === "../snippets") return { snippetAppliesToHost, visibleSnippets };
      if (name === "../terminalKeyboard") return { isImeKeyEvent };
      if (name === "./ThemeSettings") return { ThemeSettings: "ThemeSettings" };
      if (name === "./SnippetIcon") return { SnippetIcon: "SnippetIcon" };
      if (name.endsWith(".css")) return {};
      throw new Error("Unexpected module " + name);
    },
  });
  let props: Props = {
    session, grouped: false, snippets: [snippet], snippetHostId: null, snippetsAvailable: true,
    history: [], historySupported: false, theme: "system", systemDark: false,
    searchHistory: ["saved search"], onDeleteSearchHistory: terms => { deleted.push([...terms]); },
    onSearch(query, previous, remember = false) {
      searches.push({ query, previous, remember });
      return options.match !== false;
    },
    onClearSearch() { cleared++; }, onInsert: async () => {},
    onInsertSnippet: async (id, execute) => { inserts.push({ id, execute }); await insertResult(); },
    onNewSnippet() {}, onClearHistory() {}, onTheme() {}, onClose() {},
  };
  function elements() {
    const result: { node: Element; ancestors: Element[] }[] = [];
    function visit(node: any, ancestors: Element[]) {
      if (Array.isArray(node)) node.forEach(child => visit(child, ancestors));
      else if (node && typeof node === "object" && "props" in node) {
        result.push({ node, ancestors });
        visit(node.props.children, [...ancestors, node]);
      }
    }
    visit(tree, []);
    return result;
  }
  function render() {
    let steps = 0;
    while (dirty) {
      assert.ok(++steps < 20, "render loop");
      dirty = false; cursor = 0; effects = [];
      tree = exported.TerminalSidebar(props);
      for (const { node } of elements())
        if (node.props.ref) node.props.ref.current = { focus: () => { focuses++; } };
      for (const effect of effects) effect();
    }
  }
  function text(node: any): string {
    if (Array.isArray(node)) return node.map(text).join("");
    if (node && typeof node === "object") return text(node.props.children);
    return node === null || node === undefined ? "" : String(node);
  }
  function button(label: string, tab = false) {
    const found = elements().find(({ node }) => node.type === "button" &&
      (node.props["aria-label"] === label || text(node) === label) &&
      (node.props.role === "tab") === tab);
    assert.ok(found, "missing button " + label);
    return found.node;
  }
  function input() {
    return elements().find(({ node }) => node.type === "input" && node.props["data-terminal-search"] !== undefined)!.node;
  }
  function fire(node: Element, name: string, detail: Record<string, unknown> = {}) {
    const event: any = {
      detail: 1, key: "", shiftKey: false, nativeEvent: { isComposing: false, keyCode: 13 },
      defaultPrevented: false, stopped: false,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() { this.stopped = true; }, ...detail,
    };
    const item = elements().find(item => item.node === node);
    for (const current of [node, ...(item === undefined ? [] : [...item.ancestors].reverse())]) {
      current.props[name]?.(event);
      if (event.stopped) break;
    }
    render();
    return event;
  }
  async function settle() { for (let i = 0; i < 8; i++) { await Promise.resolve(); render(); } }
  render();
  return {
    searches, inserts, copies, deleted, button, input, fire, settle,
    text: () => text(tree), cleared: () => cleared, focuses: () => focuses,
    elements, insertResult(value: () => Promise<void>) { insertResult = value; },
    update(next: Partial<Props>) { props = { ...props, ...next }; dirty = true; render(); },
    edit(value: string) { fire(input(), "onChange", { target: { value } }); },
    key(nativeEvent = { isComposing: false, keyCode: 13 }, shiftKey = false) {
      return fire(input(), "onKeyDown", { key: "Enter", nativeEvent, shiftKey });
    },
    tab(label: string) { fire(button(label, true), "onClick"); },
  };
}

test("同组切换焦点保留已确认搜索，不重复查询或带入前一个会话的历史勾选", () => {
  const app = mount();
  assert.equal(app.input().props.placeholder, "在当前终端中搜索");
  app.update({ grouped: true });
  assert.equal(app.input().props.placeholder, "在当前分屏组中搜索");
  app.edit("error");
  app.key();
  const check = app.elements().find(({ node }) => node.props.type === "checkbox")!.node;
  app.fire(check, "onChange", { currentTarget: { checked: true } });
  assert.equal(app.button("删除选中的搜索历史").props.disabled, false);
  app.update({ session: { ...session, key: "other" } });
  assert.equal(app.button("删除选中的搜索历史").props.disabled, true);
  assert.equal(app.input().props.value, "error");
  assert.equal(app.button("下一个匹配").props.disabled, false);
  assert.equal(app.searches.length, 1);
});

test("输入只修改搜索草稿，确认后才查询，编辑后禁用匹配导航", () => {
  const app = mount();
  app.edit("a"); app.edit("ab");
  assert.equal(app.searches.length, 0);
  assert.equal(app.button("上一个匹配").props.disabled, true);
  app.fire(app.button("搜索"), "onClick");
  assert.deepEqual(app.searches, [{ query: "ab", previous: false, remember: true }]);
  app.fire(app.button("下一个匹配"), "onClick");
  app.fire(app.button("上一个匹配"), "onClick");
  assert.deepEqual(app.searches.map(item => item.previous), [false, false, true]);
  app.edit("abc");
  assert.equal(app.searches.length, 3);
  assert.equal(app.button("下一个匹配").props.disabled, true);
  app.key();
  assert.equal(app.searches[3].query, "abc");
  app.edit("");
  assert.equal(app.button("搜索").props.disabled, true);
  assert.ok(app.cleared() > 0);
});

test("IME 确认和旧式229键不触发查询，完成输入后显式回车才搜索", () => {
  const app = mount();
  app.fire(app.input(), "onCompositionStart");
  app.edit("你好");
  assert.equal(app.key().defaultPrevented, false);
  app.fire(app.button("搜索"), "onClick");
  app.fire(app.input(), "onCompositionEnd");
  app.key({ isComposing: true, keyCode: 13 });
  app.key({ isComposing: false, keyCode: 229 });
  assert.equal(app.searches.length, 0);
  assert.equal(app.key().defaultPrevented, true);
  assert.equal(app.searches.length, 1);
});

test("历史点击和返回搜索页不自动查询，未找到提示只属于已确认草稿", () => {
  const app = mount({ match: false });
  app.edit("missing");
  assert.doesNotMatch(app.text(), /未找到匹配内容/);
  app.key();
  assert.match(app.text(), /未找到匹配内容/);
  app.edit("different");
  assert.doesNotMatch(app.text(), /未找到匹配内容/);
  const history = app.elements().find(({ node }) => node.type === "button" && node.props.title === "saved search")!.node;
  app.fire(history, "onClick");
  assert.equal(app.input().props.value, "saved search");
  app.tab("历史"); app.tab("搜索");
  assert.equal(app.searches.length, 1);
  assert.equal(app.button("下一个匹配").props.disabled, true);
  assert.ok(app.focuses() > 0);
});

test("输入法未结束时切换页签或锁定不会让返回后的确认永久失效", () => {
  for (const hide of ["tab", "controlled tab", "lock"]) {
    const app = mount();
    app.fire(app.input(), "onCompositionStart");
    app.edit("候选词");
    if (hide === "tab") {
      app.tab("历史"); app.tab("搜索");
    } else if (hide === "controlled tab") {
      app.update({ tab: "history" }); app.update({ tab: "search" });
    } else {
      app.update({ session: { ...session, locked: { pin: true, biometrics: false } } });
      app.update({ session });
    }
    assert.equal(app.searches.length, 0, hide);
    app.key();
    assert.equal(app.searches.length, 1, hide);
  }
});

test("片段单击和按下不发送，双击仅填入，键盘激活仍可填入", async () => {
  const app = mount(); app.tab("命令片段");
  let main = app.button("填入片段 A");
  app.fire(main, "onMouseDown");
  app.fire(main, "onClick", { detail: 1 });
  app.fire(main, "onClick", { detail: 2 });
  assert.equal(app.inserts.length, 0);
  app.fire(main, "onDoubleClick"); await app.settle();
  assert.deepEqual(app.inserts, [{ id: "one", execute: false }]);
  main = app.button("填入片段 A");
  app.fire(main, "onClick", { detail: 0 }); await app.settle();
  assert.deepEqual(app.inserts.map(item => item.execute), [false, false]);
});

test("执行按钮与片段为同级控件，双击按钮不会在首写完成后再执行或填入", async () => {
  const app = mount(); app.tab("命令片段");
  const run = app.button("粘贴并执行");
  const item = app.elements().find(item => item.node === run)!;
  assert.ok(item.ancestors.every(node => node.type !== "button"));
  assert.equal(app.fire(run, "onClick", { detail: 1 }).stopped, true);
  await app.settle();
  app.fire(app.button("粘贴并执行"), "onClick", { detail: 2 });
  assert.equal(app.fire(app.button("粘贴并执行"), "onDoubleClick").stopped, true);
  await app.settle();
  assert.deepEqual(app.inserts, [{ id: "one", execute: true }]);
});

test("命令发送忙碌时旧回调也不能重入，失败显示原错误", async () => {
  let reject!: (error: Error) => void;
  const app = mount(); app.tab("命令片段");
  app.insertResult(() => new Promise((_, fail) => { reject = fail; }));
  const run = app.button("粘贴并执行");
  app.fire(run, "onClick");
  app.fire(run, "onClick");
  assert.equal(app.inserts.length, 1);
  reject(new Error("native queue rejected")); await app.settle();
  assert.match(app.text(), /native queue rejected/);
});

test("复制保留原文且不发送，已退出会话仍可复制，锁定或跨目录拒绝旧回调", async () => {
  const app = mount(); app.tab("命令片段");
  app.update({ session: { ...session, status: "exited" } });
  const copy = app.button("复制命令");
  assert.equal(copy.props.disabled, false);
  app.fire(copy, "onClick"); await app.settle();
  assert.deepEqual(app.copies, [snippet.command]);
  assert.equal(app.inserts.length, 0);
  assert.ok(app.button("命令已复制"));
  app.update({ session: { ...session, locked: { pin: true, biometrics: false } } });
  app.fire(copy, "onClick"); await app.settle();
  app.update({ session, snippetsAvailable: false });
  app.fire(copy, "onClick"); await app.settle();
  assert.equal(app.copies.length, 1);
});

test("复制失败可见且不误报成功，复制双击不重复写入剪贴板", async () => {
  const app = mount({ writeText: async () => { throw new Error("clipboard denied"); } });
  app.tab("命令片段");
  app.fire(app.button("复制命令"), "onClick"); await app.settle();
  assert.match(app.text(), /clipboard denied/);
  assert.equal(app.elements().some(({ node }) => node.props["aria-label"] === "命令已复制"), false);
  app.fire(app.button("复制命令"), "onClick", { detail: 2 });
  app.fire(app.button("复制命令"), "onDoubleClick"); await app.settle();
  assert.equal(app.copies.length, 1);
});
