import fs from "node:fs";
import path from "node:path";
import {
  locked,
  programs,
  jobs,
  download,
  run,
  output,
  copyLicense
} from "./common.mjs";

function extract(archive, directory) {
  fs.mkdirSync(directory, { recursive: true });
  run("tar", ["-xzf", archive, "--strip-components=1", "-C", directory]);
}

export async function buildUnix(outputDirectory, build, platform, arch) {
  const archives = await Promise.all(
    [locked.openssl, locked.zlib, locked.openssh].map(download)
  );
  const ssl = path.join(build, "openssl");
  const zlib = path.join(build, "zlib");
  const ssh = path.join(build, "openssh");
  const dependencies = path.join(build, "dependencies");
  extract(archives[0], ssl);
  extract(archives[1], zlib);
  extract(archives[2], ssh);
  const cflags = ["-O2", "-fPIC"];
  const ldflags = [];
  const env = { ...process.env };
  if (platform === "darwin") {
    env.MACOSX_DEPLOYMENT_TARGET = "13.0";
    cflags.push(
      "-mmacosx-version-min=13.0",
      "-Werror=unguarded-availability-new"
    );
    ldflags.push("-mmacosx-version-min=13.0");
  } else {
    ldflags.push("-Wl,--as-needed");
  }
  env.CFLAGS = cflags.join(" ");
  env.LDFLAGS = ldflags.join(" ");
  const sslTarget =
    platform === "darwin"
      ? arch === "arm64"
        ? "darwin64-arm64-cc"
        : "darwin64-x86_64-cc"
      : arch === "arm64"
      ? "linux-aarch64"
      : "linux-x86_64";
  console.log(
    `Building OpenSSL ${locked.openssl.version} (${sslTarget}, static)`
  );
  run(
    "perl",
    [
      "Configure",
      sslTarget,
      "no-shared",
      "no-tests",
      "no-module",
      "-fPIC",
      `--prefix=${dependencies}`,
      "--libdir=lib"
    ],
    { cwd: ssl, env }
  );
  run("make", [`-j${jobs}`, "build_sw"], { cwd: ssl, env });
  run("make", ["install_sw"], { cwd: ssl, env });
  console.log(`Building zlib ${locked.zlib.version} (static)`);
  run("./configure", ["--static", `--prefix=${dependencies}`], {
    cwd: zlib,
    env
  });
  run("make", [`-j${jobs}`], { cwd: zlib, env });
  run("make", ["install"], { cwd: zlib, env });
  console.log(`Building OpenSSH ${locked.openssh.version} client programs`);
  run(
    "./configure",
    [
      `--prefix=${path.join(build, "unused-install-prefix")}`,
      `--with-ssl-dir=${dependencies}`,
      `--with-zlib=${dependencies}`,
      "--without-rpath",
      "--without-pam",
      "--without-kerberos5",
      "--without-libedit",
      "--disable-security-key",
      "--disable-pkcs11"
    ],
    { cwd: ssh, env }
  );
  run("make", [`-j${jobs}`, ...programs], { cwd: ssh, env });
  for (const program of programs) {
    const file = path.join(outputDirectory, program);
    fs.copyFileSync(path.join(ssh, program), file);
    fs.chmodSync(file, 0o755);
    run("strip", platform === "darwin" ? ["-x", file] : [file]);
    if (platform === "darwin")
      run("/usr/bin/codesign", ["--force", "--sign", "-", file]);
  }
  copyLicense(
    path.join(ssh, "LICENCE"),
    outputDirectory,
    "OpenSSH-LICENCE.txt"
  );
  copyLicense(
    path.join(ssl, "LICENSE.txt"),
    outputDirectory,
    "OpenSSL-LICENSE.txt"
  );
  copyLicense(path.join(zlib, "LICENSE"), outputDirectory, "zlib-LICENSE.txt");
}

export function verifyUnix(directory, platform, arch) {
  for (const program of programs) {
    const file = path.join(directory, program);
    const header = fs.readFileSync(file);
    if (platform === "darwin") {
      if (
        header.readUInt32LE(0) !== 0xfeedfacf ||
        header.readUInt32LE(4) !== (arch === "arm64" ? 0x100000c : 0x1000007)
      )
        throw new Error(`Wrong Mach-O architecture: ${program}`);
    } else if (platform === "linux") {
      if (
        header.toString("hex", 0, 4) !== "7f454c46" ||
        header[5] !== 1 ||
        header.readUInt16LE(18) !== (arch === "arm64" ? 183 : 62)
      )
        throw new Error(`Wrong ELF architecture: ${program}`);
    }
  }
  if (platform === "darwin") {
    for (const program of programs) {
      const dependencies = output("/usr/bin/otool", [
        "-L",
        path.join(directory, program)
      ])
        .trim()
        .split("\n")
        .slice(1);
      for (const line of dependencies) {
        const name = line.trim().split(" (compatibility")[0];
        if (
          !name.startsWith("/usr/lib/") &&
          !name.startsWith("/System/Library/")
        )
          throw new Error(
            `Bundled ${program} depends on non-system library: ${name}`
          );
      }
    }
  } else if (platform === "linux") {
    for (const program of programs) {
      const linked = output("ldd", [path.join(directory, program)]);
      if (/not found|libcrypto|libssl|libz\./.test(linked))
        throw new Error(
          `Bundled ${program} has external crypto/compression dependencies:\n${linked}`
        );
    }
  }
}
