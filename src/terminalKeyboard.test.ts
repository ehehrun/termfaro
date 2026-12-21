import assert from "node:assert/strict";
import test from "node:test";
import {
  handleTerminalKeyEvent,
  isImeKeyEvent,
  type TerminalFontZoomAction,
} from "./terminalKeyboard.ts";

function keyEvent(
  type: string,
  key: string,
  keyCode: number,
  options: Partial<
    Pick<
      KeyboardEvent,
      "isComposing" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey" | "code"
    >
  > = {},
): KeyboardEvent {
  const event = new Event(type, { cancelable: true });
  Object.defineProperties(
    event,
    Object.fromEntries(
      Object.entries({
        key,
        keyCode,
        isComposing: false,
        metaKey: false,
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        code: "",
        ...options,
      }).map(([name, value]) => [name, { value }]),
    ),
  );
  return event as KeyboardEvent;
}

test("应用快捷键识别原生组合状态和旧式 229，不取消输入法默认行为", () => {
  for (const key of ["n", "k", "f", "Escape"]) {
    for (const ctrlKey of [false, true]) {
      const composing = keyEvent("keydown", key, 78, {
        isComposing: true,
        ctrlKey,
      });
      assert.equal(isImeKeyEvent(composing), true);
      assert.equal(composing.defaultPrevented, false);
    }
    const legacy = keyEvent("keydown", key, 229, { ctrlKey: true });
    assert.equal(isImeKeyEvent(legacy), true);
    assert.equal(legacy.defaultPrevented, false);
    assert.equal(isImeKeyEvent(keyEvent("keydown", key, 78)), false);
  }
});

test("WebKit 组合期的真实确认、取消和候选导航键不进入终端键盘解析", () => {
  let searches = 0;
  for (const [key, code] of [
    ["Enter", 13],
    ["Escape", 27],
    ["ArrowLeft", 37],
    ["ArrowUp", 38],
    ["ArrowRight", 39],
    ["ArrowDown", 40],
    [" ", 32],
    ["Backspace", 8],
    ["Tab", 9],
  ] as const) {
    for (const type of ["keydown", "keypress", "keyup"]) {
      const event = keyEvent(type, key, code, { isComposing: true });
      assert.equal(
        handleTerminalKeyEvent(event, () => searches++),
        false,
      );
      assert.equal(event.defaultPrevented, false);
    }
  }
  assert.equal(searches, 0);
});

test("日文组合中的 Control 字母操作保留给输入法，不触发搜索或应用快捷键", () => {
  let searches = 0;
  for (const [key, code] of [
    ["f", 70],
    ["n", 78],
    ["k", 75],
  ] as const) {
    const event = keyEvent("keydown", key, code, {
      isComposing: true,
      ctrlKey: true,
    });
    assert.equal(isImeKeyEvent(event), true);
    assert.equal(
      handleTerminalKeyEvent(event, () => searches++),
      false,
    );
    assert.equal(event.defaultPrevented, false);
  }
  assert.equal(searches, 0);
});

test("229 仍交给 xterm，保留旧式组合事件和数字标点输入", () => {
  let searches = 0;
  for (const isComposing of [false, true]) {
    for (const key of ["Process", "1", "。", "f"]) {
      for (const type of ["keydown", "keyup"]) {
        const event = keyEvent(type, key, 229, {
          isComposing,
          ctrlKey: key === "f",
        });
        assert.equal(isImeKeyEvent(event), true);
        assert.equal(
          handleTerminalKeyEvent(event, () => searches++),
          true,
        );
        assert.equal(event.defaultPrevented, false);
      }
    }
  }
  assert.equal(searches, 0);
});

test("普通搜索快捷键仅在按下时触发一次，其他字符和终端控制键继续传递", () => {
  for (const modifier of ["metaKey", "ctrlKey"] as const) {
    let searches = 0;
    for (const type of ["keydown", "keypress", "keyup"]) {
      const event = keyEvent(type, "F", 70, { [modifier]: true });
      const handled = handleTerminalKeyEvent(event, () => searches++);
      assert.equal(handled, type !== "keydown");
      assert.equal(event.defaultPrevented, type === "keydown");
    }
    assert.equal(searches, 1);
  }
  for (const [key, code] of [
    ["f", 70],
    ["1", 49],
    ["Enter", 13],
    ["Escape", 27],
  ] as const) {
    const event = keyEvent("keydown", key, code);
    assert.equal(
      handleTerminalKeyEvent(event, () => assert.fail("unexpected search")),
      true,
    );
    assert.equal(event.defaultPrevented, false);
  }
});

test("字体缩放接受对应平台修饰键和数字键盘，只有 keydown 调整字号", () => {
  for (const usesMetaKey of [true, false]) {
    const actions: TerminalFontZoomAction[] = [];
    const fontZoom = {
      usesMetaKey,
      onFontZoom: (action: TerminalFontZoomAction) => actions.push(action),
    };
    const shortcuts = [
      ["+", "Equal", true, "increase"],
      ["=", "Equal", false, "increase"],
      ["-", "Minus", false, "decrease"],
      ["0", "Digit0", false, "reset"],
      ["Unidentified", "NumpadAdd", false, "increase"],
      ["Unidentified", "NumpadEqual", false, "increase"],
      ["Unidentified", "NumpadSubtract", false, "decrease"],
      ["Unidentified", "Numpad0", false, "reset"],
      ["0", "Numpad0", false, "reset"],
    ] as const;
    for (const [key, code, shiftKey] of shortcuts) {
      for (const type of ["keydown", "keypress", "keyup"]) {
        const event = keyEvent(type, key, 0, {
          code,
          shiftKey,
          metaKey: usesMetaKey,
          ctrlKey: !usesMetaKey,
        });
        assert.equal(
          handleTerminalKeyEvent(event, () => assert.fail("search"), fontZoom),
          false,
        );
        assert.equal(event.defaultPrevented, true);
      }
    }
    assert.deepEqual(actions, shortcuts.map((shortcut) => shortcut[3]));
  }
});

test("字体缩放保留输入法、原生终端控制键和无选项的调用", () => {
  const onSearch = () => assert.fail("unexpected search");
  const onFontZoom = () => assert.fail("unexpected font zoom");
  const mac = { usesMetaKey: true, onFontZoom };
  const other = { usesMetaKey: false, onFontZoom };
  const passthrough = [
    [keyEvent("keydown", "-", 189, { ctrlKey: true }), mac],
    [keyEvent("keydown", "-", 189, { metaKey: true }), other],
    [keyEvent("keydown", "+", 187, { ctrlKey: true, metaKey: true }), mac],
    [keyEvent("keydown", "=", 187, { ctrlKey: true, altKey: true }), other],
    [keyEvent("keydown", "-", 189), other],
    [keyEvent("keydown", "_", 189, { ctrlKey: true, shiftKey: true }), other],
    [keyEvent("keydown", "Insert", 45, { code: "Numpad0", ctrlKey: true }), other],
    [keyEvent("keydown", "+", 229, { ctrlKey: true }), other],
    [keyEvent("keydown", "=", 187, { ctrlKey: true }), undefined],
  ] as const;
  for (const [event, fontZoom] of passthrough) {
    assert.equal(handleTerminalKeyEvent(event, onSearch, fontZoom), true);
    assert.equal(event.defaultPrevented, false);
  }
  const composing = keyEvent("keydown", "0", 48, {
    isComposing: true,
    ctrlKey: true,
  });
  assert.equal(handleTerminalKeyEvent(composing, onSearch, other), false);
  assert.equal(composing.defaultPrevented, false);
});
