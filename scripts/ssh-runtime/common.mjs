import fs from "node:fs";
import fsp from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";

export const root = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
export const lockPath = path.join(root, "scripts/ssh-runtime.lock.json");
export const locked = JSON.parse(fs.readFileSync(lockPath, "utf8"));
export const cache = path.join(root, "src-tauri/target/ssh-build");
export const programs = ["ssh", "scp", "sftp", "ssh-keygen"];
export const jobs = Math.min(os.availableParallelism(), 6);

export function hash(file) {
  return crypto
    .createHash("sha256")
    .update(fs.readFileSync(file))
    .digest("hex");
}

export function run(program, args, options = {}) {
  const result = spawnSync(program, args, {
    cwd: root,
    env: process.env,
    stdio: "inherit",
    ...options
  });
  if (result.error) throw result.error;
  if (result.status !== 0)
    throw new Error(`${program} failed (${result.status})`);
  return result.stdout;
}

export function output(program, args, options = {}) {
  return run(program, args, {
    stdio: ["ignore", "pipe", "pipe"],
    encoding: "utf8",
    ...options
  });
}

export async function download(source) {
  const archive = path.join(cache, path.basename(new URL(source.url).pathname));
  if (fs.existsSync(archive) && hash(archive) === source.sha256) return archive;
  console.log(`Downloading verified source: ${path.basename(archive)}`);
  const signal = AbortSignal.timeout(600_000);
  const retryDelays = [1_000, 3_000];
  let response;
  for (let attempt = 0; ; attempt++) {
    response = await fetch(source.url, { signal });
    if (response.ok && response.body !== null) break;
    await response.body?.cancel();
    if (
      attempt === retryDelays.length ||
      ![502, 503, 504].includes(response.status)
    )
      throw new Error(`Download failed: ${source.url} (${response.status})`);
    const wait = retryDelays[attempt];
    console.warn(`HTTP ${response.status} from ${source.url}, retrying in ${wait / 1000}s`);
    await delay(wait, undefined, { signal });
  }
  const temporary = `${archive}.download-${process.pid}`;
  const file = await fsp.open(temporary, "wx", 0o600);
  let length = 0;
  try {
    try {
      for await (const chunk of response.body) {
        length += chunk.length;
        if (length > 200 * 1024 * 1024)
          throw new Error("SSH dependency archive exceeds 200 MiB");
        await file.writeFile(chunk);
      }
    } finally {
      await file.close();
    }
    const actual = hash(temporary);
    if (actual !== source.sha256)
      throw new Error(
        `SHA-256 mismatch for ${path.basename(archive)}: expected ${source.sha256}, got ${actual} (${length} bytes, ${response.headers.get("content-type")})`
      );
    await fsp.rename(temporary, archive);
  } catch (error) {
    await fsp.rm(temporary, { force: true });
    throw error;
  }
  return archive;
}

export function copyLicense(source, outputDirectory, name) {
  fs.copyFileSync(source, path.join(outputDirectory, name));
}

export function verifyExecutableRuntime(directory, platform) {
  const suffix = platform === "win32" ? ".exe" : "";
  const env = { ...process.env, PATH: "", SSH_ASKPASS_REQUIRE: "never" };
  const ssh = spawnSync(path.join(directory, "ssh" + suffix), ["-V"], {
    env,
    encoding: "utf8"
  });
  if (ssh.error) throw ssh.error;
  if (ssh.status !== 0)
    throw new Error(`Bundled ssh failed without system PATH: ${ssh.stderr}`);
  console.log(ssh.stderr.trim());
  const temporary = fs.mkdtempSync(
    path.join(os.tmpdir(), "termfaro-bundled-key-check-")
  );
  try {
    const identity = path.join(temporary, "identity");
    run(
      path.join(directory, "ssh-keygen" + suffix),
      ["-q", "-t", "ed25519", "-N", "", "-f", identity],
      { env }
    );
    run(path.join(directory, "ssh-keygen" + suffix), ["-l", "-f", identity], {
      env
    });
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
}
