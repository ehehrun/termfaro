import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import {
  root,
  lockPath,
  locked,
  cache,
  programs,
  hash,
  verifyExecutableRuntime
} from "./ssh-runtime/common.mjs";
import { buildUnix, verifyUnix } from "./ssh-runtime/unix.mjs";
import { buildWindows, verifyWindows } from "./ssh-runtime/windows.mjs";
import {
  runtimeTarget,
  nativeTarget,
  validateRuntimeHost
} from "./ssh-runtime/target.mjs";

const script = fileURLToPath(import.meta.url);

export async function prepareRuntime(target) {
  validateRuntimeHost(target);
  if (locked.schemaVersion !== 1)
    throw new Error("Unsupported SSH runtime lock format");
  const { platform, arch } = target;
  const native = platform === process.platform && arch === process.arch;
  const destination = native
    ? path.join(root, "src-tauri/resources/ssh")
    : path.join(root, "src-tauri/target/ssh-runtime", `${platform}-${arch}`);
  const fingerprint = crypto.createHash("sha256");
  for (const file of [
    script,
    ...[
      "common.mjs",
      "target.mjs",
      ...(platform === "win32" ? ["windows.mjs", "zip.ps1"] : ["unix.mjs"])
    ].map(name => path.join(root, "scripts/ssh-runtime", name)),
    lockPath
  ])
    fingerprint.update(fs.readFileSync(file));
  fingerprint.update(`${platform}-${arch}`);
  const expectedFingerprint = fingerprint.digest("hex");

  function cachedRuntimeMatches() {
    const manifestPath = path.join(destination, "runtime.json");
    if (!fs.existsSync(manifestPath)) return false;
    const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
    if (
      manifest.fingerprint !== expectedFingerprint ||
      manifest.platform !== platform ||
      manifest.arch !== arch
    )
      return false;
    const names = Object.keys(manifest.files).sort();
    const actual = fs
      .readdirSync(destination)
      .filter(name => name !== "runtime.json")
      .sort();
    if (JSON.stringify(names) !== JSON.stringify(actual)) return false;
    for (const name of names) {
      const file = path.join(destination, name);
      if (!fs.lstatSync(file).isFile() || hash(file) !== manifest.files[name])
        return false;
    }
    const suffix = platform === "win32" ? ".exe" : "";
    return programs.every(program => names.includes(program + suffix));
  }

  function verifyRuntime(directory) {
    if (platform === "win32") verifyWindows(directory, arch);
    else verifyUnix(directory, platform, arch);
    if (native) verifyExecutableRuntime(directory, platform);
    else
      console.log(
        `Static Windows SSH verification passed (${arch}); execution was not tested on this host`
      );
  }

  fs.mkdirSync(cache, { recursive: true });
  const preparationLock = path.join(cache, `prepare-${platform}-${arch}.lock`);
  const lockFile = fs.openSync(preparationLock, "wx");
  let build;
  let prepared;
  try {
    if (cachedRuntimeMatches()) {
      verifyRuntime(destination);
      console.log(`Verified bundled SSH runtime: ${platform}-${arch}`);
      return destination;
    }
    console.log(`Preparing bundled SSH runtime: ${platform}-${arch}`);
    // Configure embeds installation prefixes in the clients. Keep those source paths
    // independent of the developer's checkout, while staging on the destination volume.
    build = fs.mkdtempSync(path.join(os.tmpdir(), "termfaro-ssh-build-"));
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    prepared = fs.mkdtempSync(path.join(path.dirname(destination), ".termfaro-ssh-"));
    if (platform === "win32") await buildWindows(prepared, build, arch);
    else await buildUnix(prepared, build, platform, arch);
    fs.writeFileSync(
      path.join(prepared, "NOTICE.txt"),
      `Termfaro bundles OpenSSH client tools.\nOpenSSH Portable: ${locked.openssh.version}\nOpenSSL: ${locked.openssl.version} (statically linked on macOS/Linux)\nzlib: ${locked.zlib.version} (statically linked on macOS/Linux)\nWindows tools: ${locked.windows.version} (official Microsoft Win32-OpenSSH distribution)\nSources and SHA-256 pins: scripts/ssh-runtime.lock.json\nNo SSH server/service is installed. Dependency downloads occur only during build preparation.\n`
    );
    verifyRuntime(prepared);
    const files = Object.fromEntries(
      fs
        .readdirSync(prepared)
        .sort()
        .map(name => [name, hash(path.join(prepared, name))])
    );
    fs.writeFileSync(
      path.join(prepared, "runtime.json"),
      JSON.stringify(
        {
          schemaVersion: 1,
          platform,
          arch,
          fingerprint: expectedFingerprint,
          openssh:
            platform === "win32"
              ? locked.windows.version
              : locked.openssh.version,
          files
        },
        null,
        2
      ) + "\n"
    );
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    fs.rmSync(destination, { recursive: true, force: true });
    fs.renameSync(prepared, destination);
    console.log(`Prepared SSH runtime at ${destination}`);
    return destination;
  } finally {
    if (prepared !== undefined) fs.rmSync(prepared, { recursive: true, force: true });
    if (build !== undefined) fs.rmSync(build, { recursive: true, force: true });
    fs.closeSync(lockFile);
    fs.rmSync(preparationLock);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === script) {
  const { values } = parseArgs({ options: { target: { type: "string" } } });
  const triple =
    values.target === undefined
      ? process.env.TAURI_ENV_TARGET_TRIPLE
      : values.target;
  await prepareRuntime(
    triple === undefined ? nativeTarget() : runtimeTarget(triple)
  );
}
