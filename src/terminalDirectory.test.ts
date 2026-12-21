import assert from "node:assert/strict";
import test from "node:test";
import { windowsTerminalDirectory } from "./terminalDirectory.ts";

test("Windows 目录报告保留盘符、UNC、中文、空格和特殊字符原文", () => {
  for (const directory of [
    "C:\\",
    "c:/AiApp/objkube",
    "C:\\项目 dir # $(literal)\\尾部 空格 ",
    "C:\\literal $HOME\\%USERPROFILE%",
    "\\\\server\\share",
    "\\\\server\\share\\项目 dir",
    "//server/share/folder",
  ]) {
    assert.equal(windowsTerminalDirectory("9;" + directory), directory);
    assert.equal(windowsTerminalDirectory('9;"' + directory + '"'), directory);
  }
});

test("目录报告拒绝不相关 OSC、相对路径、设备路径和无效内容", () => {
  for (const data of [
    "",
    "1;notification",
    "4;1;50",
    "9;",
    '9;""',
    "9;relative/path",
    "9;C:relative",
    "9;\\root-relative",
    "9;\\\\server",
    "9;\\\\server\\",
    "9;\\\\.\\pipe\\local",
    "9;\\\\?\\C:\\local",
    "9;file:///C:/local",
    '9;"C:\\mismatched',
    '9;C:\\mismatched"',
    "9;C:\\path\u0000hidden",
    "9;C:\\path\nnext",
    "9;C:\\path\u001bnext",
    "9;C:\\path\u0085next",
    "9;C:\\path:stream",
    "9;C:\\invalid?name",
    "9;C:\\invalid*name",
  ])
    assert.equal(windowsTerminalDirectory(data), null, data);
});

test("目录报告使用 UTF-8 字节上限，超长内容不替换为截断路径", () => {
  const maximum = "C:\\" + "a".repeat(4093);
  assert.equal(windowsTerminalDirectory("9;" + maximum), maximum);
  assert.equal(windowsTerminalDirectory('9;"' + maximum + '"'), maximum);
  assert.equal(windowsTerminalDirectory("9;" + maximum + "a"), null);
  assert.equal(windowsTerminalDirectory("9;C:\\" + "终".repeat(1365)), null);
  assert.equal(windowsTerminalDirectory("9;C:\\" + "a".repeat(20_000)), null);
});
