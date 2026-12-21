const triples = {
  "x86_64-pc-windows-msvc": ["win32", "x64"],
  "aarch64-pc-windows-msvc": ["win32", "arm64"],
  "x86_64-apple-darwin": ["darwin", "x64"],
  "aarch64-apple-darwin": ["darwin", "arm64"],
  "x86_64-unknown-linux-gnu": ["linux", "x64"],
  "aarch64-unknown-linux-gnu": ["linux", "arm64"]
};

export function runtimeTarget(triple) {
  if (!Object.hasOwn(triples, triple))
    throw new Error(`Unsupported desktop SSH target: ${triple}`);
  const [platform, arch] = triples[triple];
  return { triple, platform, arch };
}

export function desktopTarget(platform, arch) {
  const platforms = { windows: "win32", macos: "darwin", linux: "linux" };
  if (!Object.hasOwn(platforms, platform))
    throw new Error(`Unsupported desktop build platform: ${platform}`);
  if (arch !== "x64" && arch !== "arm64")
    throw new Error(`Unsupported desktop build architecture: ${arch}`);
  const triple = Object.keys(triples).find(
    triple =>
      triples[triple][0] === platforms[platform] && triples[triple][1] === arch
  );
  return runtimeTarget(triple);
}

export function nativeTarget() {
  const platforms = { win32: "windows", darwin: "macos", linux: "linux" };
  if (!Object.hasOwn(platforms, process.platform))
    throw new Error(`Unsupported desktop host: ${process.platform}`);
  return desktopTarget(platforms[process.platform], process.arch);
}

export function validateRuntimeHost(target) {
  if (
    target.platform !== "win32" &&
    (target.platform !== process.platform || target.arch !== process.arch)
  )
    throw new Error(
      `Build ${target.triple} on a matching host; Unix SSH cross-compilation is not configured`
    );
}
