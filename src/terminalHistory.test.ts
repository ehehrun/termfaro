import assert from "node:assert/strict";
import test from "node:test";
import { parseTerminalHistory } from "./terminalHistory.ts";

const nonce = "57389791-7ce6-47d8-a3a0-08b85ddfe528";

test("历史记录协议保留已确认命令中的中文、引号、多行与转义字符", () => {
  assert.deepEqual(parseTerminalHistory("P;TermfaroHistory=1;" + nonce, nonce), {
    type: "available",
  });
  for (const [escaped, command] of [
    ['printf "%s" "项目 dir"', 'printf "%s" "项目 dir"'],
    ["echo one\\x3becho two", "echo one;echo two"],
    ["printf 'a'\\x0aprintf 'b'", "printf 'a'\nprintf 'b'"],
    ["printf 'a'\\x0d\\x09printf 'b'", "printf 'a'\r\tprintf 'b'"],
    ["echo C:\\\\Projects\\\\objkube", "echo C:\\Projects\\objkube"],
    ["echo \\\\x41", "echo \\x41"],
    ["printf '\\xC3\\xa9'", "printf 'é'"],
    ["  echo 原样保留  ", "  echo 原样保留  "],
    ["echo 😀", "echo 😀"],
    ["\ufeffecho literal", "\ufeffecho literal"],
    ["\\xef\\xbb\\xbfecho literal", "\ufeffecho literal"],
  ]) {
    assert.deepEqual(
      parseTerminalHistory("E;" + escaped + ";" + nonce, nonce),
      {
        type: "command",
        command,
      },
    );
  }
});

test("历史记录拒绝伪造身份、其他 OSC 和不完整或无效的转义内容", () => {
  for (const frame of [
    "P;TermfaroHistory=1;different-nonce",
    "P;TermfaroHistory=0;" + nonce,
    "P;Cwd=C:\\;" + nonce,
    "E;echo safe;different-nonce",
    "E;echo safe",
    "E;echo safe;" + nonce + "extra",
    "E;;" + nonce,
    "E;echo one;echo two;" + nonce,
    "E;echo raw\nline;" + nonce,
    "E;echo raw\u001bline;" + nonce,
    "E;echo raw\u0000line;" + nonce,
    "E;echo \\x00;" + nonce,
    "E;echo \\xFF;" + nonce,
    "E;echo \\xC3;" + nonce,
    "E;echo \\n;" + nonce,
    "E;echo \\xGG;" + nonce,
    "E;echo \\x0;" + nonce,
    "E;echo \\;" + nonce,
    "E;echo \\q;" + nonce,
    "C;echo safe;" + nonce,
  ])
    assert.equal(parseTerminalHistory(frame, nonce), null, frame);
  assert.equal(parseTerminalHistory("P;TermfaroHistory=1;", ""), null);
});

test("历史记录限制解码后的 UTF-8 字节数，不截断命令", () => {
  const atLimit = "a".repeat(32768);
  assert.deepEqual(parseTerminalHistory("E;" + atLimit + ";" + nonce, nonce), {
    type: "command",
    command: atLimit,
  });
  assert.deepEqual(
    parseTerminalHistory("E;" + "\\x3b".repeat(32768) + ";" + nonce, nonce),
    { type: "command", command: ";".repeat(32768) },
  );
  for (const body of [
    atLimit + "a",
    "终".repeat(10923),
    "\\x3b".repeat(32769),
    "a".repeat(200_000),
  ])
    assert.equal(parseTerminalHistory("E;" + body + ";" + nonce, nonce), null);
});
