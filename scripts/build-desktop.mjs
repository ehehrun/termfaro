import path from "node:path";
import { parseArgs } from "node:util";
import { prepareRuntime } from "./prepare-ssh.mjs";
import { root, jobs, run } from "./ssh-runtime/common.mjs";
import { desktopTarget, validateRuntimeHost } from "./ssh-runtime/target.mjs";
import { packageWindows } from "./package-windows.mjs";
import { packageWindowsSingle } from "./package-windows-single.mjs";

const { values } = parseArgs({
  options: {
    platform: { type: "string" },
    arch: { type: "string" },
    bundles: { type: "string" },
    runner: { type: "string" },
    ci: { type: "boolean" },
    "no-sign": { type: "boolean" }
  }
});
if (values.platform === undefined || values.arch === undefined)
  throw new Error(
    "Specify --platform windows|macos|linux and --arch x64|arm64"
  );
const target = desktopTarget(values.platform, values.arch);
validateRuntimeHost(target);
const bundleOptions = {
  win32: ["nsis", "msi", "all", "portable", "single"],
  darwin: ["app", "dmg", "all"],
  linux: ["deb", "rpm", "appimage", "all"]
};
const bundles =
  values.bundles === undefined
    ? bundleOptions[target.platform][0]
    : values.bundles;
if (!bundleOptions[target.platform].includes(bundles))
  throw new Error(`Unsupported ${values.platform} bundle: ${bundles}`);
if (
  target.platform === "win32" &&
  process.platform !== "win32" &&
  bundles !== "nsis" &&
  bundles !== "portable" &&
  bundles !== "single"
)
  throw new Error(
    "MSI requires a Windows host; cross-compilation supports NSIS, portable or single only"
  );

const runner =
  values.runner === undefined
    ? target.platform === "win32" && process.platform !== "win32"
      ? "cargo-xwin"
      : undefined
    : values.runner;
if (runner === "") throw new Error("Build runner cannot be empty");
const directory = await prepareRuntime(target);
const config = {
  build: { beforeBuildCommand: "npm run clean:build && npm run build" },
  bundle: {
    resources: {
      "resources/ssh/": null,
      [directory + path.sep]: "ssh/"
    }
  }
};
if (bundles === "single") {
  config.bundle.resources[directory + path.sep] = null;
  config.bundle.resources["resources/shell-integration/zsh/.zshenv"] = null;
  config.bundle.resources[
    "resources/shell-integration/zsh/integration.zsh"
  ] = null;
}
const args = [
  path.join(root, "node_modules/@tauri-apps/cli/tauri.js"),
  "build",
  "--target",
  target.triple,
  "--config",
  JSON.stringify(config)
];
if (bundles === "single") args.push("--no-bundle", "--features", "single-file");
else if (bundles === "portable") args.push("--no-bundle");
else args.push("--bundles", bundles);
if (runner !== undefined) args.push("--runner", runner);
if (values.ci) args.push("--ci");
if (values["no-sign"]) args.push("--no-sign");
args.push("--", "--locked", "-j", String(jobs));
run(process.execPath, args, {
  env: { ...process.env, TERMFARO_SSH_RUNTIME_DIR: directory }
});
if (bundles === "portable") packageWindows(target, directory);
if (bundles === "single") packageWindowsSingle(target, directory);
