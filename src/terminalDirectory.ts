const utf8 = new TextEncoder();

export function windowsTerminalDirectory(data: string): string | null {
  if (!data.startsWith("9;") || data.length > 4100) return null;
  let directory = data.slice(2);
  if (directory.startsWith('"') && directory.endsWith('"'))
    directory = directory.slice(1, -1);
  if (
    directory.length === 0 ||
    utf8.encode(directory).length > 4096 ||
    /[\u0000-\u001f\u007f-\u009f<>"|?*]/u.test(directory)
  )
    return null;
  if (/^[a-z]:[/\\]/iu.test(directory))
    return directory.slice(2).includes(":") ? null : directory;
  const unc = directory.match(/^[/\\]{2}([^/\\]+)[/\\]([^/\\]+)(?:[/\\].*)?$/u);
  if (
    unc === null ||
    [".", ".."].includes(unc[1]) ||
    [".", ".."].includes(unc[2]) ||
    directory.includes(":")
  )
    return null;
  return directory;
}
