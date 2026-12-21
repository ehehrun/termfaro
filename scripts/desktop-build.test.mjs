import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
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

test("an HTTP 200 error page fails verification without entering the SSH cache", async (t) => {
  const name = `ssh-download-test-${randomUUID()}.tar.gz`;
  const archive = path.join(cache, name);
  const page = "<html>Unavailable</html>";
  const server = createServer((_request, response) => {
    response.writeHead(200, { "Content-Type": "text/html" }).end(page);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  fs.mkdirSync(cache, { recursive: true });
  const source = {
    url: `http://127.0.0.1:${server.address().port}/${name}`,
    sha256: createHash("sha256").update("expected archive").digest("hex")
  };
  await assert.rejects(download(source), (error) => {
    assert.match(error.message, /SHA-256 mismatch/);
    assert.ok(error.message.includes(createHash("sha256").update(page).digest("hex")));
    assert.ok(error.message.includes("text/html"));
    assert.ok(!error.message.includes(page));
    return true;
  });
  assert.ok(!fs.readdirSync(cache).some(file => file.startsWith(name)));
});

test("first build can clear a stale bundle without a local Cargo registry", (t) => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "termfaro-clean-"));
  t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
  const target = path.join(directory, "target");
  const bundle = path.join(target, "release", "bundle");
  fs.mkdirSync(bundle, { recursive: true });
  fs.writeFileSync(path.join(bundle, "previous.deb"), "old package");
  const result = spawnSync(process.execPath, ["scripts/clean-build.mjs"], {
    cwd: root,
    encoding: "utf8",
    env: {
      ...process.env,
      CARGO_HOME: path.join(directory, "cargo"),
      CARGO_TARGET_DIR: target,
      TAURI_ENV_DEBUG: "false"
    }
  });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(fs.existsSync(bundle), false);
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
