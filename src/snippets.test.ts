import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import {
  snippetAppliesToHost,
  snippetCommandError,
  snippetTerminalCommandError,
  visibleSnippets,
} from "./snippets.ts";
import type { Snippet } from "./types.ts";

const global: Snippet = {
  id: "global",
  name: "Global",
  group: "",
  command: "pwd",
};

test("外层弹窗在按下图标时获得焦点，随后仍能选中图标", () => {
  const file = "./components/SnippetEditor.tsx";
  const source = ts.createSourceFile(
    file,
    readFileSync(new URL(file, import.meta.url), "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TSX,
  );
  let effect = "";
  let focus = "";
  let select = "";
  let close = "";
  function visit(node: ts.Node) {
    if (ts.isCallExpression(node) && node.expression.getText() === "useEffect")
      effect = node.getText();
    if (ts.isFunctionDeclaration(node) && node.name?.text === "closeIconPicker")
      close = node.getText();
    if (
      ts.isJsxAttribute(node) && node.initializer &&
      ts.isJsxExpression(node.initializer) && node.initializer.expression
    ) {
      const handler = node.initializer.expression.getText();
      if (node.name.getText() === "onFocus") focus = handler;
      if (node.name.getText() === "onClick" && handler.includes("choice.id"))
        select = handler;
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.ok(effect && select && close);
  const code = ts.transpileModule(
    `${close}\n${effect}\n;({ focus: ${focus || "undefined"}, select: ${select} })`,
    { compilerOptions: { target: ts.ScriptTarget.ES2022 } },
  ).outputText;

  class Node {
    readonly parent: Node | null;
    constructor(parent: Node | null = null) {
      this.parent = parent;
    }
    contains(target: Node | null): boolean {
      return target === this || (target !== null && this.contains(target.parent));
    }
  }
  const dialog = new Node();
  const form = new Node(dialog);
  const picker = new Node(form);
  const option = new Node(new Node(picker));
  const nameField = new Node(form);

  function openPicker() {
    const document = new EventTarget();
    const state = { open: true, draft: global, focusedTrigger: false };
    let cleanup!: () => void;
    const handlers = runInNewContext(code, {
      Node,
      document,
      active: true,
      busy: false,
      iconPickerOpen: true,
      iconPicker: { current: picker },
      iconTrigger: { current: { focus() { state.focusedTrigger = true; } } },
      choice: { id: "cloud" },
      draft: global,
      setCustomIcon() {},
      setIconPickerOpen(open: boolean) { state.open = open; },
      setDraft(draft: Snippet) { state.draft = draft; },
      useEffect(register: () => () => void) { cleanup = register(); },
    });
    function dispatch(type: string, target: Node) {
      const event = new Event(type);
      Object.defineProperty(event, "target", { value: target });
      document.dispatchEvent(event);
      if (type === "focusin" && form.contains(target)) handlers.focus?.(event);
    }
    return { handlers, dispatch, state, cleanup };
  }

  const click = openPicker();
  click.dispatch("pointerdown", option);
  click.dispatch("focusin", dialog);
  assert.equal(click.state.open, true);
  click.handlers.select();
  assert.equal(click.state.draft.icon, "cloud");
  assert.equal(click.state.open, false);
  assert.equal(click.state.focusedTrigger, true);
  click.cleanup();

  const keyboard = openPicker();
  keyboard.dispatch("focusin", option);
  assert.equal(keyboard.state.open, true);
  keyboard.dispatch("focusin", nameField);
  assert.equal(keyboard.state.open, false);
  keyboard.cleanup();

  const outsideClick = openPicker();
  outsideClick.dispatch("pointerdown", nameField);
  assert.equal(outsideClick.state.open, false);
  outsideClick.cleanup();
});

test("侧栏组可原地折叠，新搜索展示匹配项，清除后恢复原折叠状态", () => {
  const file = "./components/TerminalSidebar.tsx";
  const source = ts.createSourceFile(
    file,
    readFileSync(new URL(file, import.meta.url), "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TSX,
  );
  let groups = "";
  let changeQuery = "";
  const declarations: string[] = [];
  function visit(node: ts.Node) {
    if (
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(({ name }) =>
        ["searchingSnippets", "hiddenGroups"].includes(name.getText()),
      )
    ) declarations.push(node.getText());
    if (ts.isFunctionDeclaration(node) && node.name?.text === "toggleSnippetGroup")
      declarations.push(node.getText());
    if (ts.isCallExpression(node) && node.expression.getText() === "snippetGroups.map")
      groups = node.getText();
    if (
      ts.isJsxAttribute(node) &&
      node.name.getText() === "onChange" &&
      node.initializer && ts.isJsxExpression(node.initializer) &&
      node.initializer.expression?.getText().includes("setSnippetQuery(")
    )
      changeQuery = node.initializer.expression.getText();
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.ok(groups && changeQuery);

  const code = ts.transpileModule(
    `${declarations.join("\n")}\n;({ groups: ${groups}, changeQuery: ${changeQuery} })`,
    {
      compilerOptions: {
        jsx: ts.JsxEmit.React,
        jsxFactory: "element",
        target: ts.ScriptTarget.ES2022,
      },
    },
  ).outputText;
  const named = { ...global, id: "deploy", group: " 运维#1 " };
  const other = { ...global, id: "diagnose", group: "诊断" };
  let collapsedGroups = new Set<string>();
  let collapsedSearchGroups = new Set<string>();
  let snippetQuery = "";
  function render(order = [global, named, other]) {
    const view = runInNewContext(code, {
      Folder: "folder",
      ChevronRight: "chevron",
      id: "test-sidebar",
      snippetGroups: order.map((snippet) => [snippet.group, [snippet]]),
      renderSnippet: (snippet: Snippet) => snippet,
      element: (type: string, props: unknown, ...children: unknown[]) => ({
        type, props, children,
      }),
      collapsedGroups,
      collapsedSearchGroups,
      snippetQuery,
      setSnippetQuery: (value: string) => { snippetQuery = value; },
      setCollapsedGroups: (update: (previous: Set<string>) => Set<string>) => {
        collapsedGroups = update(collapsedGroups);
      },
      setCollapsedSearchGroups(next: Set<string> | ((previous: Set<string>) => Set<string>)) {
        collapsedSearchGroups = typeof next === "function"
          ? next(collapsedSearchGroups)
          : next;
      },
    });
    const group = view.groups.find(({ props }: { props?: Record<string, string> }) =>
      props?.["aria-label"] === named.group,
    );
    return { button: group.children[0].children[0], children: group.children[1], view };
  }

  const initial = render();
  assert.equal(initial.button.props["aria-expanded"], true);
  assert.equal(initial.button.props["aria-controls"], initial.children.props.id);
  assert.equal(initial.children.children[0][0], named);
  assert.equal(initial.view.groups[0][0], global);
  initial.button.props.onClick();
  const sorted = render([global, other, named]);
  assert.equal(sorted.button.props["aria-expanded"], false);
  assert.equal(sorted.children.props.hidden, true);

  sorted.view.changeQuery({ target: { value: "pwd" } });
  const searching = render();
  assert.equal(searching.children.props.hidden, false);
  searching.button.props.onClick();
  const foldedSearch = render();
  assert.equal(foldedSearch.children.props.hidden, true);
  foldedSearch.view.changeQuery({ target: { value: "pw" } });
  const newSearch = render();
  assert.equal(newSearch.children.props.hidden, false);
  newSearch.view.changeQuery({ target: { value: "" } });
  const cleared = render();
  assert.equal(cleared.children.props.hidden, true);
  cleared.button.props.onClick();
  assert.equal(render().children.props.hidden, false);
});

test("命令片段允许多行和制表符保存，终端只接收单行命令", () => {
  assert.equal(snippetTerminalCommandError("  printf '%s' '你好'  "), null);
  for (const command of ["pwd\nls", "pwd\r\nls\r\n", "printf\t'你好'"]) {
    assert.equal(snippetCommandError(command), null);
    assert.equal(
      snippetTerminalCommandError(command),
      "此片段包含换行或制表符，请从片段库复制后手动粘贴。",
    );
  }
  assert.equal(snippetCommandError(" \r\n\t "), "请填写名称与命令。");
  for (const control of ["\0", "\x1b", "\x7f", "\x9b", "\u2028", "\r"]) {
    const command = `printf 'one'${control}printf 'two'`;
    assert.equal(snippetCommandError(command), "片段命令含有不支持的控制字符。");
    assert.equal(snippetTerminalCommandError(command), snippetCommandError(command));
  }
});

test("命令片段按 UTF-8 字节数检查存储上限", () => {
  const prefix = "😀".repeat(16_383) + "\r\n";
  assert.equal(snippetCommandError(prefix + "ab"), null);
  assert.equal(
    snippetCommandError(prefix + "abc"),
    "片段命令不能超过 65,536 字节。",
  );
});

test("旧片段与空绑定为全局，非空绑定只精确匹配非空主机上下文", () => {
  for (const hostId of [null, "host", "different", ""])
    for (const snippet of [global, { ...global, hostIds: [] }])
      assert.equal(snippetAppliesToHost(snippet, hostId), true);
  const raw = [" Host#1 ", "host-2", "主机Ａ"];
  const bound = { ...global, hostIds: raw };
  for (const hostId of raw)
    assert.equal(snippetAppliesToHost(bound, hostId), true);
  for (const hostId of [null, "Host#1", "host#1", "host-1", "主机A"])
    assert.equal(snippetAppliesToHost(bound, hostId), false);
  assert.strictEqual(bound.hostIds, raw);
  assert.deepEqual(raw, [" Host#1 ", "host-2", "主机Ａ"]);
});

test("先按主机范围筛选再搜索名称、分组、命令，名称按数字自然排序", () => {
  const snippets: Snippet[] = [
    {
      ...global,
      id: "ten",
      name: "Deploy 10",
      group: "Ops",
      hostIds: ["selected"],
    },
    {
      ...global,
      id: "foreign",
      name: "Deploy 1",
      group: "Ops",
      hostIds: ["other"],
    },
    {
      ...global,
      id: "two",
      name: "Deploy 2",
      group: "Ops",
      command: "Echo CURRENT",
    },
    {
      ...global,
      id: "local-only",
      name: "Backup",
      group: "Archive",
      hostIds: [],
    },
  ];
  assert.deepEqual(
    visibleSnippets(snippets, "selected", "DEPLOY", "asc", "en").map(
      (item) => item.id,
    ),
    ["two", "ten"],
  );
  assert.deepEqual(
    visibleSnippets(snippets, "selected", "ops", "desc", "en").map(
      (item) => item.id,
    ),
    ["ten", "two"],
  );
  assert.deepEqual(
    visibleSnippets(snippets, "selected", "current", "asc", "en").map(
      (item) => item.id,
    ),
    ["two"],
  );
  assert.deepEqual(
    visibleSnippets(snippets, null, "", "asc", "en").map((item) => item.id),
    ["local-only", "two"],
  );
  assert.deepEqual(
    visibleSnippets(snippets, "other", "", "asc", "en").map((item) => item.id),
    ["local-only", "foreign", "two"],
  );
});

test("排序复制集合、保留原对象和相同名称次序，不改写命令、分组或绑定", () => {
  const snippets: Snippet[] = [
    { ...global, id: "z", name: "Zulu", hostIds: ["host", " host "] },
    {
      ...global,
      id: "a",
      name: "alpha",
      group: " Raw ",
      command: "  echo A  ",
    },
    { ...global, id: "accent", name: "ÁLPHA", command: "echo B" },
    { ...global, id: "case", name: "Alpha", command: "echo C", hostIds: [] },
  ];
  const before = JSON.stringify(snippets);
  const ascending = visibleSnippets(snippets, "host", "", "asc", "en");
  const descending = visibleSnippets(snippets, "host", "", "desc", "en");
  assert.notStrictEqual(ascending, snippets);
  assert.deepEqual(
    ascending.map((item) => item.id),
    ["a", "accent", "case", "z"],
  );
  assert.deepEqual(
    descending.map((item) => item.id),
    ["z", "a", "accent", "case"],
  );
  for (const item of ascending)
    assert.strictEqual(
      item,
      snippets.find((source) => source.id === item.id),
    );
  assert.equal(JSON.stringify(snippets), before);
  assert.deepEqual(
    visibleSnippets(snippets, "host", "  echo A  ", "asc", "en"),
    [snippets[1]],
  );
});

test("搜索尊重语言大小写规则，同 ID 的非当前上下文由调用者禁止访问", () => {
  const snippets: Snippet[] = [
    { ...global, id: "turkish", name: "IŞIK", hostIds: ["host"] },
    { ...global, id: "global", name: "Light" },
  ];
  assert.deepEqual(visibleSnippets(snippets, "host", "ışık", "asc", "tr"), [
    snippets[0],
  ]);
  assert.deepEqual(visibleSnippets(snippets, null, "ışık", "asc", "tr"), []);
  assert.deepEqual(visibleSnippets(snippets, null, "", "asc", "en"), [
    snippets[1],
  ]);
});
