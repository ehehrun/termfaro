import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import type {
  ILink,
  ILinkProvider,
  Terminal as XtermTerminal,
} from "@xterm/xterm";
import {
  canActivateTerminalLink,
  isTerminalLinkDrag,
} from "./terminalLinks.ts";

Object.defineProperty(globalThis, "self", {
  value: globalThis,
  configurable: true,
});
const require = createRequire(import.meta.url);
const { Terminal } = require("@xterm/xterm") as typeof import("@xterm/xterm");
const { WebLinksAddon } =
  require("@xterm/addon-web-links") as typeof import("@xterm/addon-web-links");

const plainClick = {
  button: 0,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
};

function linkFixture(
  columns: number,
  activate: (event: MouseEvent, uri: string) => void = () => {},
) {
  const terminal = new Terminal({ cols: columns, rows: 12 });
  let registered: ILinkProvider | undefined;
  const register = terminal.registerLinkProvider.bind(terminal);
  terminal.registerLinkProvider = (provider) => {
    registered = provider;
    return register(provider);
  };
  const addon = new WebLinksAddon(activate);
  terminal.loadAddon(addon);
  assert.ok(registered);
  return { terminal, provider: registered, addon };
}

async function write(terminal: XtermTerminal, content: string) {
  await new Promise<void>((resolve) => terminal.write(content, resolve));
}

async function linksAt(provider: ILinkProvider, row: number) {
  return new Promise<ILink[] | undefined>((resolve) =>
    provider.provideLinks(row, resolve),
  );
}

test("终端链接仅由对应平台修饰键和左键激活，保留拖拽与其他鼠标手势", () => {
  const commandClick = { ...plainClick, metaKey: true };
  const controlClick = { ...plainClick, ctrlKey: true };
  assert.equal(canActivateTerminalLink(commandClick, true, false), true);
  assert.equal(canActivateTerminalLink(controlClick, false, false), true);
  assert.equal(canActivateTerminalLink(controlClick, true, false), false);
  assert.equal(canActivateTerminalLink(commandClick, false, false), false);
  for (const mac of [true, false]) {
    const activation = mac ? commandClick : controlClick;
    assert.equal(canActivateTerminalLink(plainClick, mac, false), false);
    assert.equal(canActivateTerminalLink(activation, mac, true), false);
    for (const event of [
      { ...activation, button: 1 },
      { ...activation, button: 2 },
      { ...activation, altKey: true },
      { ...activation, shiftKey: true },
      { ...activation, metaKey: true, ctrlKey: true },
    ])
      assert.equal(canActivateTerminalLink(event, mac, false), false);
  }
});

test("TUI 保留旧选区时仍可单击打开链接，新的选择或拖动不会误打开", () => {
  const selection = { start: { x: 1, y: 2 }, end: { x: 9, y: 2 } };
  const press = { x: 100, y: 40, selection };
  const event = { ...plainClick, metaKey: true, clientX: 100, clientY: 40 };
  const unchanged = { start: { x: 1, y: 2 }, end: { x: 9, y: 2 } };
  assert.equal(isTerminalLinkDrag(press, event, unchanged), false);
  assert.equal(
    canActivateTerminalLink(
      event,
      true,
      isTerminalLinkDrag(press, event, unchanged),
    ),
    true,
  );
  assert.equal(
    isTerminalLinkDrag(press, { ...event, clientX: 101 }, unchanged),
    false,
  );
  assert.equal(
    isTerminalLinkDrag(press, { ...event, clientX: 104 }, unchanged),
    false,
  );
  assert.equal(
    isTerminalLinkDrag(press, { ...event, clientX: 105 }, unchanged),
    true,
  );
  assert.equal(
    isTerminalLinkDrag(
      press,
      { ...event, clientX: 103, clientY: 43 },
      unchanged,
    ),
    true,
  );
  assert.equal(
    isTerminalLinkDrag(press, event, {
      start: { x: 1, y: 2 },
      end: { x: 10, y: 2 },
    }),
    true,
  );
  assert.equal(
    isTerminalLinkDrag({ ...press, selection: undefined }, event, selection),
    true,
  );
  assert.equal(isTerminalLinkDrag(press, event, undefined), false);
  assert.equal(
    isTerminalLinkDrag(press, event, {
      start: { x: 4, y: 2 },
      end: { x: 4, y: 2 },
    }),
    false,
  );
  assert.equal(isTerminalLinkDrag(null, event, undefined), false);
});

test("真实 xterm 与官方 provider 识别截图中的括号网址，不包含括号和尾随标点", async (t) => {
  const { terminal, provider } = linkFixture(80);
  t.after(() => terminal.dispose());
  await write(
    terminal,
    "链接 (\x1b[4mhttps://www.tinkercad.com/\x1b[0m)\r\n" +
      "Spline (https://spline.design/).\r\n",
  );
  const first = await linksAt(provider, 1);
  const second = await linksAt(provider, 2);
  assert.deepEqual(
    first?.map(({ text, range }) => ({ text, range })),
    [
      {
        text: "https://www.tinkercad.com/",
        range: { start: { x: 7, y: 1 }, end: { x: 32, y: 1 } },
      },
    ],
  );
  assert.deepEqual(
    second?.map(({ text, range }) => ({ text, range })),
    [
      {
        text: "https://spline.design/",
        range: { start: { x: 9, y: 2 }, end: { x: 30, y: 2 } },
      },
    ],
  );
});

test("真实终端缓冲区中的中文、emoji 和软换行保留完整 URL 与实际单元格位置", async (t) => {
  const { terminal, provider } = linkFixture(20);
  t.after(() => terminal.dispose());
  const url = "https://example.com/😀/路径?x=1&y=%23v#part";
  await write(terminal, `中😀 (${url})\r\n`);
  assert.equal(terminal.buffer.active.getLine(1)!.isWrapped, true);
  assert.equal(terminal.buffer.active.getLine(2)!.isWrapped, true);
  for (const row of [1, 2, 3]) {
    const links = await linksAt(provider, row);
    assert.deepEqual(
      links?.map(({ text, range }) => ({ text, range })),
      [
        {
          text: url,
          range: { start: { x: 6, y: 1 }, end: { x: 7, y: 3 } },
        },
      ],
    );
  }
});

test("官方 provider 保留 IPv6、查询与片段，并通过同一点击策略激活原网址", async (t) => {
  const opened: string[] = [];
  const { terminal, provider } = linkFixture(80, (event, uri) => {
    if (canActivateTerminalLink(event, true, false)) opened.push(uri);
  });
  t.after(() => terminal.dispose());
  const url = "http://[::1]:3000/dashboard?mode=1#test";
  await write(terminal, `地址 ${url} next\r\n`);
  const links = await linksAt(provider, 1);
  assert.ok(links);
  assert.equal(links.length, 1);
  assert.equal(links[0].text, url);
  assert.deepEqual(links[0].range, {
    start: { x: 6, y: 1 },
    end: { x: 44, y: 1 },
  });
  links[0].activate(plainClick as MouseEvent, links[0].text);
  links[0].activate(
    { ...plainClick, button: 2, metaKey: true } as MouseEvent,
    links[0].text,
  );
  assert.deepEqual(opened, []);
  links[0].activate(
    { ...plainClick, metaKey: true } as MouseEvent,
    links[0].text,
  );
  assert.deepEqual(opened, [url]);
});

test("真实 provider 不把其他协议和无效主机误识别为普通网页链接", async (t) => {
  const { terminal, provider } = linkFixture(100);
  t.after(() => terminal.dispose());
  await write(
    terminal,
    "javascript:alert(1) file:///tmp/local ftp://example.com/path https:///missing\r\n",
  );
  assert.deepEqual(await linksAt(provider, 1), []);
});

test("官方 addon 注销真实 provider 后，终端销毁不会重复注销", () => {
  const terminal = new Terminal();
  const register = terminal.registerLinkProvider.bind(terminal);
  let disposals = 0;
  terminal.registerLinkProvider = (provider) => {
    const registration = register(provider);
    return {
      dispose() {
        disposals += 1;
        registration.dispose();
      },
    };
  };
  const addon = new WebLinksAddon(() => {});
  terminal.loadAddon(addon);
  addon.dispose();
  assert.equal(disposals, 1);
  terminal.dispose();
  assert.equal(disposals, 1);
});
