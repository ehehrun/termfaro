import fs from "node:fs";
import path from "node:path";
import { root, locked, programs, download, run, copyLicense } from "./common.mjs";

const system = new Set([
  "bcryptprimitives.dll",
  "kernel32.dll",
  "advapi32.dll",
  "bcrypt.dll",
  "crypt32.dll",
  "cryptbase.dll",
  "ntdll.dll",
  "ws2_32.dll",
  "secur32.dll",
  "user32.dll",
  "userenv.dll",
  "msvcrt.dll",
  "wtsapi32.dll",
  "iphlpapi.dll",
  "rpcrt4.dll",
  "shell32.dll",
  "shlwapi.dll",
  "ole32.dll",
  "oleaut32.dll",
  "combase.dll",
  "version.dll",
  "psapi.dll",
  "dbghelp.dll",
  "netapi32.dll",
  "normaliz.dll",
  "winhttp.dll",
  "ncrypt.dll",
  "ntmarta.dll",
  "wintrust.dll",
  "sspicli.dll",
  "gdi32.dll",
  "comctl32.dll",
  "dwmapi.dll",
  "imm32.dll",
  "cfgmgr32.dll",
  "setupapi.dll"
]);

export function isSystemDll(name) {
  return system.has(name) || /^(api-ms-win-|ext-ms-win-)/.test(name);
}

export function peImports(file, arch) {
  const bytes = fs.readFileSync(file);
  const pe = bytes.readUInt32LE(0x3c);
  if (bytes.toString("ascii", pe, pe + 4) !== "PE\0\0")
    throw new Error(`Invalid PE executable: ${file}`);
  const machine = bytes.readUInt16LE(pe + 4);
  if (machine !== (arch === "arm64" ? 0xaa64 : 0x8664))
    throw new Error(`Wrong PE architecture: ${file}`);
  const sections = bytes.readUInt16LE(pe + 6);
  const optional = pe + 24;
  const sectionTable = optional + bytes.readUInt16LE(pe + 20);
  const directory =
    optional + (bytes.readUInt16LE(optional) === 0x20b ? 112 : 96);
  function offset(rva) {
    for (let index = 0; index < sections; index++) {
      const section = sectionTable + index * 40;
      const start = bytes.readUInt32LE(section + 12);
      const length = Math.max(
        bytes.readUInt32LE(section + 8),
        bytes.readUInt32LE(section + 16)
      );
      if (rva >= start && rva < start + length)
        return rva - start + bytes.readUInt32LE(section + 20);
    }
    throw new Error(`Invalid PE import address: ${file}`);
  }
  const imports = [];
  const importRva = bytes.readUInt32LE(directory + 8);
  if (importRva === 0) return imports;
  for (
    let entry = offset(importRva);
    bytes.readUInt32LE(entry + 12) !== 0;
    entry += 20
  ) {
    const name = offset(bytes.readUInt32LE(entry + 12));
    imports.push(
      bytes.toString("ascii", name, bytes.indexOf(0, name)).toLowerCase()
    );
  }
  return imports;
}

export function extractZip(archive, directory) {
  if (process.platform === "win32") {
    // Use ZipFile's two-argument overload on Windows PowerShell and .NET Framework.
    run("powershell.exe", [
      "-NoProfile",
      "-NonInteractive",
      "-ExecutionPolicy",
      "Bypass",
      "-File",
      path.join(root, "scripts/ssh-runtime/zip.ps1"),
      "extract",
      archive,
      directory
    ]);
  } else {
    run("unzip", ["-q", archive, "-d", directory]);
  }
}

export async function buildWindows(outputDirectory, build, arch) {
  const archive = await download(locked.windows[arch]);
  const unpacked = path.join(build, "windows");
  extractZip(archive, unpacked);
  const directories = fs
    .readdirSync(unpacked)
    .map(name => path.join(unpacked, name))
    .filter(file => fs.statSync(file).isDirectory());
  if (directories.length !== 1)
    throw new Error("Unexpected official OpenSSH ZIP layout");
  const source = directories[0];
  const names = new Map(
    fs.readdirSync(source).map(name => [name.toLowerCase(), name])
  );
  const pending = programs.map(program => program + ".exe");
  const copied = new Set();
  while (pending.length > 0) {
    const name = pending.pop().toLowerCase();
    if (copied.has(name)) continue;
    const actual = names.get(name);
    if (actual === undefined)
      throw new Error(`Official Windows bundle is missing ${name}`);
    const file = path.join(source, actual);
    fs.copyFileSync(file, path.join(outputDirectory, name));
    copied.add(name);
    for (const dependency of peImports(file, arch)) {
      if (names.has(dependency)) pending.push(dependency);
      else if (!isSystemDll(dependency))
        throw new Error(
          `Windows OpenSSH requires an unbundled dependency: ${dependency}`
        );
    }
  }
  const licenses = [...names.values()].filter(name =>
    /licen[cs]e|notices?/i.test(name)
  );
  if (licenses.length === 0)
    throw new Error("Official Windows OpenSSH licenses are missing");
  for (const name of licenses)
    copyLicense(
      path.join(source, name),
      outputDirectory,
      `Windows-OpenSSH-${name}`
    );
}

export function verifyWindows(directory, arch) {
  const names = new Map(
    fs.readdirSync(directory).map(name => [name.toLowerCase(), name])
  );
  const pending = programs.map(program => program + ".exe");
  const checked = new Set();
  while (pending.length > 0) {
    const name = pending.pop();
    if (checked.has(name)) continue;
    const actual = names.get(name);
    if (actual === undefined)
      throw new Error(`Windows SSH runtime is missing ${name}`);
    checked.add(name);
    for (const dependency of peImports(path.join(directory, actual), arch)) {
      if (names.has(dependency)) pending.push(dependency);
      else if (!isSystemDll(dependency))
        throw new Error(
          `Windows SSH requires an unbundled dependency: ${dependency}`
        );
    }
  }
}
