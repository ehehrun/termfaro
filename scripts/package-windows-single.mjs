import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { root, hash } from "./ssh-runtime/common.mjs";
import { desktopTarget } from "./ssh-runtime/target.mjs";
import { peImports, isSystemDll } from "./ssh-runtime/windows.mjs";
import { verifiedWindowsRuntime, windowsRelease } from "./package-windows.mjs";

export function verifySingleWindowsExecutable(
  executable,
  target,
  runtimeDirectory
) {
  if (target.platform !== "win32")
    throw new Error("Single-file EXE packaging requires a Windows target");
  const manifest = verifiedWindowsRuntime(target, runtimeDirectory);
  const imports = peImports(executable, target.arch);
  const binary = fs.readFileSync(executable);
  const pe = binary.readUInt32LE(0x3c);
  if (binary.readUInt16LE(pe + 24 + 68) !== 2)
    throw new Error("Single-file EXE must use the Windows GUI subsystem");
  for (const dependency of imports) {
    if (!isSystemDll(dependency))
      throw new Error(
        `Single-file EXE requires an external DLL: ${dependency}`
      );
  }
  const manifestPath = path.join(runtimeDirectory, "runtime.json");
  const marker = `TERMFARO_SINGLE_FILE_V1:${target.arch}:${hash(manifestPath)}`;
  if (!binary.includes(Buffer.from(marker)))
    throw new Error(
      "Executable was not built with the matching single-file SSH payload"
    );
  for (const name of [...Object.keys(manifest.files), "runtime.json"]) {
    if (!binary.includes(fs.readFileSync(path.join(runtimeDirectory, name))))
      throw new Error(
        `Single-file EXE is missing embedded SSH resource: ${name}`
      );
  }
}

export function packageWindowsSingle(target, runtimeDirectory) {
  const release = windowsRelease(target);
  const executable = path.join(release, "termfaro.exe");
  verifySingleWindowsExecutable(executable, target, runtimeDirectory);
  const config = JSON.parse(
    fs.readFileSync(path.join(root, "src-tauri/tauri.conf.json"), "utf8")
  );
  const output = path.join(release, "bundle/single");
  const file = path.join(
    output,
    `${config.productName}_${config.version}_windows_${target.arch}.exe`
  );
  fs.mkdirSync(output, { recursive: true });
  fs.copyFileSync(executable, file);
  const sha256 = hash(file);
  fs.writeFileSync(file + ".sha256", `${sha256}  ${path.basename(file)}\n`);
  console.log(`Single-file Windows executable: ${file}`);
  console.log(
    `Verified embedded SSH payload and system-only DLL imports; SHA-256 ${sha256}`
  );
  return { file, bytes: fs.statSync(file).size, sha256 };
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
  packageWindowsSingle(
    desktopTarget("windows", values.arch),
    path.resolve(values["runtime-dir"])
  );
}
