import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import test from "node:test";
import { desktopTarget, runtimeTarget } from "./ssh-runtime/target.mjs";
import { cache, download, root, hash } from "./ssh-runtime/common.mjs";

test("a gateway timeout retries the same SSH source before caching verified bytes", async (t) => {
  const name = `ssh-download-test-${randomUUID()}.tar.gz`;
  const archive = path.join(cache, name);
  const bytes = Buffer.from("test archive bytes");
  const requests = [];
  const server = createServer((request, response) => {
    requests.push(request.url);
    if (requests.length === 1) {
      response.writeHead(504).end("Gateway Timeout");
    } else {
      response.end(bytes);
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(async () => {
    const closed = once(server, "close");
    server.close();
    await closed;
  });
  fs.mkdirSync(cache, { recursive: true });
  t.after(() => fs.rmSync(archive, { force: true }));
  const source = {
    url: `http://127.0.0.1:${server.address().port}/${name}`,
    sha256: createHash("sha256").update(bytes).digest("hex")
  };
  assert.equal(await download(source), archive);
  assert.deepEqual(fs.readFileSync(archive), bytes);
  assert.equal(await download(source), archive);
  assert.deepEqual(requests, [`/${name}`, `/${name}`]);
});

test("explicit Windows target does not inherit the build host architecture", () => {
  assert.deepEqual(desktopTarget("windows", "x64"), {
    triple: "x86_64-pc-windows-msvc",
    platform: "win32",
    arch: "x64"
  });
  assert.deepEqual(runtimeTarget("aarch64-apple-darwin"), {
    triple: "aarch64-apple-darwin",
    platform: "darwin",
    arch: "arm64"
  });
  assert.equal(
    desktopTarget("linux", "arm64").triple,
    "aarch64-unknown-linux-gnu"
  );
});

test("mobile and unknown targets never become desktop Unix targets", () => {
  for (const triple of [
    "aarch64-apple-ios",
    "aarch64-linux-android",
    "armv7-linux-androideabi",
    "x86_64-unknown-freebsd"
  ])
    assert.throws(
      () => runtimeTarget(triple),
      /Unsupported desktop SSH target/
    );
  assert.throws(
    () => desktopTarget("ios", "arm64"),
    /Unsupported desktop build platform/
  );
  assert.throws(
    () => desktopTarget("windows", "ia32"),
    /Unsupported desktop build architecture/
  );
});

test("preparation rejects mobile before replacing an existing runtime", () => {
  const manifest = path.join(root, "src-tauri/resources/ssh/runtime.json");
  const before = fs.existsSync(manifest) ? hash(manifest) : null;
  const result = spawnSync(
    process.execPath,
    ["scripts/prepare-ssh.mjs", "--target", "aarch64-apple-ios"],
    {
      cwd: root,
      encoding: "utf8"
    }
  );
  assert.equal(result.status, 1);
  assert.match(
    result.stderr,
    /Unsupported desktop SSH target: aarch64-apple-ios/
  );
  assert.equal(fs.existsSync(manifest) ? hash(manifest) : null, before);
});

test("Windows builds reject incompatible installer formats before invoking build tools", () => {
  const result = spawnSync(
    process.execPath,
    [
      "scripts/build-desktop.mjs",
      "--platform",
      "windows",
      "--arch",
      "x64",
      "--bundles",
      "dmg"
    ],
    {
      cwd: root,
      encoding: "utf8"
    }
  );
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Unsupported windows bundle: dmg/);
  assert.equal(result.stdout, "");
});

test(
  "MSI cannot silently use a non-Windows host",
  { skip: process.platform === "win32" },
  () => {
    const result = spawnSync(
      process.execPath,
      [
        "scripts/build-desktop.mjs",
        "--platform",
        "windows",
        "--arch",
        "x64",
        "--bundles",
        "msi"
      ],
      {
        cwd: root,
        encoding: "utf8"
      }
    );
    assert.equal(result.status, 1);
    assert.match(result.stderr, /MSI requires a Windows host/);
    assert.equal(result.stdout, "");
  }
);

test("single-file output cannot use macOS or Linux desktop targets", () => {
  for (const platform of ["macos", "linux"]) {
    const result = spawnSync(
      process.execPath,
      [
        "scripts/build-desktop.mjs",
        "--platform",
        platform,
        "--arch",
        process.arch,
        "--bundles",
        "single"
      ],
      { cwd: root, encoding: "utf8" }
    );
    assert.equal(result.status, 1);
    assert.match(result.stderr, /Unsupported .* bundle: single|matching host/);
    assert.equal(result.stdout, "");
  }
});

test("single-file packaging requires an explicit verified runtime directory", () => {
  const result = spawnSync(
    process.execPath,
    ["scripts/package-windows-single.mjs", "--arch", "x64"],
    { cwd: root, encoding: "utf8" }
  );
  assert.equal(result.status, 1);
  assert.match(result.stderr, /--runtime-dir <verified Windows SSH directory>/);
  assert.equal(result.stdout, "");
});
