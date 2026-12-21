import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import {
  createZip,
  extractZip,
  directoryHashes,
  packageWindows
} from "./package-windows.mjs";
import { desktopTarget } from "./ssh-runtime/target.mjs";
import { run } from "./ssh-runtime/common.mjs";

test("real ZIP retains hidden shell resources, Unicode names and exact file bytes", () => {
  const temporary = fs.mkdtempSync(
    path.join(os.tmpdir(), "termfaro portable [zip] ")
  );
  try {
    const name = "Termfaro space [资源];$";
    const directory = path.join(temporary, name);
    const shell = path.join(directory, "shell-integration/zsh");
    fs.mkdirSync(shell, { recursive: true });
    const hidden = path.join(shell, ".zshenv");
    fs.writeFileSync(hidden, "export ZDOTDIR='原目录'\n");
    fs.writeFileSync(
      path.join(directory, "binary bytes.bin"),
      Buffer.from([0, 255, 128, 10])
    );
    fs.writeFileSync(path.join(directory, "报告.txt"), "exact content\r\n");
    if (process.platform === "win32") run("attrib.exe", ["+h", hidden]);
    const expected = directoryHashes(directory);
    const archive = path.join(temporary, name + ".zip");
    createZip(directory, archive);
    const extraction = path.join(temporary, "extracted");
    extractZip(archive, extraction);
    assert.deepEqual(fs.readdirSync(extraction), [name]);
    assert.deepEqual(directoryHashes(path.join(extraction, name)), expected);
    assert.equal(Object.keys(expected).length, 3);
    assert.ok(
      fs.existsSync(
        path.join(extraction, name, "shell-integration/zsh/.zshenv")
      )
    );
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
});

test("ZIP creation refuses to append stale files into an existing archive", () => {
  const temporary = fs.mkdtempSync(
    path.join(os.tmpdir(), "termfaro-zip-existing-")
  );
  try {
    const archive = path.join(temporary, "existing.zip");
    fs.writeFileSync(archive, "old artifact");
    assert.throws(
      () => createZip(temporary, archive),
      /Archive already exists/
    );
    assert.equal(fs.readFileSync(archive, "utf8"), "old artifact");
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
});

test("the shared OpenSSH and portable extractor rejects a truncated ZIP", (t) => {
  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), "termfaro [zip] "));
  t.after(() => fs.rmSync(temporary, { recursive: true, force: true }));
  const source = path.join(temporary, "OpenSSH-Win64");
  const archive = source + ".zip";
  const destination = path.join(temporary, "windows");
  fs.mkdirSync(source);
  fs.writeFileSync(path.join(source, "NOTICE.txt"), "test");
  createZip(source, archive);
  // Strip the end-of-central-directory record from the comment-free archive.
  fs.truncateSync(archive, fs.statSync(archive).size - 22);
  assert.throws(() => extractZip(archive, destination), {
    message: /^(powershell\.exe|unzip) failed \(\d+\)$/
  });
  assert.equal(
    fs.existsSync(path.join(destination, "OpenSSH-Win64", "NOTICE.txt")),
    false
  );
});

test("portable packaging rejects a macOS SSH manifest before changing outputs", () => {
  const temporary = fs.mkdtempSync(
    path.join(os.tmpdir(), "termfaro-portable-runtime-")
  );
  try {
    fs.writeFileSync(
      path.join(temporary, "runtime.json"),
      JSON.stringify({
        schemaVersion: 1,
        platform: "darwin",
        arch: "arm64",
        files: {}
      })
    );
    assert.throws(
      () => packageWindows(desktopTarget("windows", "x64"), temporary),
      /SSH runtime does not match Windows x64/
    );
    assert.deepEqual(fs.readdirSync(temporary), ["runtime.json"]);
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
});
