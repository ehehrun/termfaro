import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import { root, run } from "./ssh-runtime/common.mjs";
import { nativeTarget, runtimeTarget } from "./ssh-runtime/target.mjs";

const { values } = parseArgs({
  options: {
    target: { type: "string" },
    debug: { type: "boolean" }
  }
});
const target = runtimeTarget(
  values.target ?? process.env.TAURI_ENV_TARGET_TRIPLE ?? nativeTarget().triple
);
const debug = values.debug === true || process.env.TAURI_ENV_DEBUG === "true";
const profile = debug ? "debug" : "release";
const manifest = path.join(root, "src-tauri/Cargo.toml");
const cwd = path.dirname(manifest);
const env = {
  ...process.env,
  GIT_CONFIG_GLOBAL: process.platform === "win32" ? "NUL" : "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1"
};
const metadata = JSON.parse(
  run(
    "cargo",
    [
      "metadata", "--manifest-path", manifest, "--no-deps",
      "--format-version", "1", "--locked", "--offline"
    ],
    { cwd, env, stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" }
  )
);
const args = [
  "clean", "--manifest-path", manifest,
  "--package", "termfaro", "--locked", "--offline"
];
if (!debug) args.push("--release");

for (const triple of ["", target.triple]) {
  const directory = path.join(metadata.target_directory, triple, profile);
  // On a fresh runner, even a package-scoped clean needs the crates.io index.
  if (fs.existsSync(path.join(directory, ".fingerprint")))
    run("cargo", triple ? [...args, "--target", triple] : args, { cwd, env });

  for (const name of ["build", ".fingerprint"]) {
    const cache = path.join(directory, name);
    if (!fs.existsSync(cache)) continue;
    for (const entry of fs.readdirSync(cache, { withFileTypes: true })) {
      if (entry.isDirectory() && /^termato-[0-9a-f]{16}$/.test(entry.name))
        fs.rmSync(path.join(cache, entry.name), { recursive: true });
    }
  }
  fs.rmSync(path.join(directory, "bundle"), { recursive: true, force: true });
}
fs.rmSync(path.join(metadata.target_directory, "local-releases"), {
  recursive: true,
  force: true
});
console.log(
  `Cleared previous ${profile} application builds and packages for ${target.triple}`
);
