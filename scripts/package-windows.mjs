import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { root, hash, programs, run } from "./ssh-runtime/common.mjs";
import { desktopTarget } from "./ssh-runtime/target.mjs";
import { extractZip, peImports, verifyWindows } from "./ssh-runtime/windows.mjs";

export { extractZip };

export function createZip(directory, archive) {
  if (fs.existsSync(archive))
    throw new Error(`Archive already exists: ${archive}`);
  if (process.platform === "win32") {
    run("powershell.exe", [
      "-NoProfile",
      "-NonInteractive",
      "-ExecutionPolicy",
      "Bypass",
      "-File",
      path.join(root, "scripts/ssh-runtime/zip.ps1"),
      "create",
      directory,
      archive
    ]);
  } else {
    run("zip", ["-q", "-r", archive, path.basename(directory)], {
      cwd: path.dirname(directory)
    });
  }
}

function copyResource(source, destination) {
  const metadata = fs.lstatSync(source);
  if (metadata.isDirectory()) {
    fs.mkdirSync(destination, { recursive: true });
    for (const name of fs.readdirSync(source))
      copyResource(path.join(source, name), path.join(destination, name));
  } else if (metadata.isFile()) {
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    fs.copyFileSync(source, destination, fs.constants.COPYFILE_EXCL);
  } else {
    throw new Error(
      `Portable resources must be regular files or directories: ${source}`
    );
  }
}

export function directoryHashes(directory) {
  const files = {};
  function visit(current) {
    for (const entry of fs.readdirSync(current, { withFileTypes: true })) {
      const file = path.join(current, entry.name);
      if (entry.isDirectory()) visit(file);
      else if (entry.isFile())
        files[path.relative(directory, file)] = hash(file);
      else throw new Error(`Unexpected portable resource type: ${file}`);
    }
  }
  visit(directory);
  return Object.fromEntries(
    Object.entries(files).sort(([left], [right]) => left.localeCompare(right))
  );
}

export function verifiedWindowsRuntime(target, runtimeDirectory) {
  if (target.platform !== "win32")
    throw new Error("Portable EXE packaging requires a Windows target");
  const manifest = JSON.parse(
    fs.readFileSync(path.join(runtimeDirectory, "runtime.json"), "utf8")
  );
  if (
    manifest.schemaVersion !== 1 ||
    manifest.platform !== "win32" ||
    manifest.arch !== target.arch
  )
    throw new Error(`SSH runtime does not match Windows ${target.arch}`);
  const expected = Object.keys(manifest.files).sort();
  const actual = fs
    .readdirSync(runtimeDirectory)
    .filter(name => name !== "runtime.json")
    .sort();
  if (JSON.stringify(expected) !== JSON.stringify(actual))
    throw new Error("SSH runtime contains missing or undeclared files");
  for (const name of expected) {
    const file = path.join(runtimeDirectory, name);
    if (!fs.lstatSync(file).isFile() || hash(file) !== manifest.files[name])
      throw new Error(`SSH runtime hash mismatch: ${name}`);
  }
  if (programs.some(name => expected.includes(name)))
    throw new Error(
      "Unix SSH executables cannot join a Windows portable package"
    );
  verifyWindows(runtimeDirectory, target.arch);
  return manifest;
}

export function windowsRelease(target) {
  const targetDirectory =
    process.env.CARGO_TARGET_DIR === undefined
      ? path.join(root, "src-tauri/target")
      : path.resolve(root, "src-tauri", process.env.CARGO_TARGET_DIR);
  return path.join(targetDirectory, target.triple, "release");
}

export function packageWindows(target, runtimeDirectory) {
  verifiedWindowsRuntime(target, runtimeDirectory);
  const release = windowsRelease(target);
  const executable = path.join(release, "termfaro.exe");
  peImports(executable, target.arch);
  const config = JSON.parse(
    fs.readFileSync(path.join(root, "src-tauri/tauri.conf.json"), "utf8")
  );
  const name = `${config.productName}_${config.version}_windows_${target.arch}`;
  const output = path.join(release, "bundle/portable");
  const directory = path.join(output, name);
  const archive = path.join(output, name + ".zip");
  fs.mkdirSync(output, { recursive: true });
  fs.rmSync(directory, { recursive: true, force: true });
  fs.rmSync(archive, { force: true });
  copyResource(executable, path.join(directory, "termfaro.exe"));
  for (const [source, destination] of Object.entries(config.bundle.resources)) {
    const targetPath = path.resolve(directory, destination);
    if (
      targetPath !== directory &&
      !targetPath.startsWith(directory + path.sep)
    )
      throw new Error(`Portable resource escapes its package: ${destination}`);
    copyResource(
      source === "resources/ssh/"
        ? runtimeDirectory
        : path.resolve(root, "src-tauri", source),
      targetPath
    );
  }
  const files = directoryHashes(directory);
  createZip(directory, archive);
  const verification = fs.mkdtempSync(path.join(output, ".verify-"));
  try {
    extractZip(archive, verification);
    const unpacked = directoryHashes(path.join(verification, name));
    if (JSON.stringify(unpacked) !== JSON.stringify(files))
      throw new Error(
        "Portable ZIP contents do not match the prepared package"
      );
  } finally {
    fs.rmSync(verification, { recursive: true, force: true });
  }
  const sha256 = hash(archive);
  fs.writeFileSync(
    archive + ".sha256",
    `${sha256}  ${path.basename(archive)}\n`
  );
  console.log(`Portable Windows package: ${archive}`);
  console.log(`Verified ${Object.keys(files).length} files; SHA-256 ${sha256}`);
  return { directory, archive, sha256, files };
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  const { values } = parseArgs({
    options: { arch: { type: "string" }, "runtime-dir": { type: "string" } }
  });
  if (values.arch === undefined || values["runtime-dir"] === undefined)
    throw new Error(
      "Specify --arch x64|arm64 and --runtime-dir <verified Windows SSH directory>"
    );
  packageWindows(
    desktopTarget("windows", values.arch),
    path.resolve(values["runtime-dir"])
  );
}
