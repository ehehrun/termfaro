import type { MessageKey } from "./i18n";
import type { Snippet } from "./types";

const commandEncoder = new TextEncoder();
const invalidCommandControls =
  /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u2028\u2029]|\r(?!\n)/u;

export function snippetCommandError(command: string): MessageKey | null {
  if (invalidCommandControls.test(command)) return "片段命令含有不支持的控制字符。";
  if (command.trim() === "") return "请填写名称与命令。";
  if (commandEncoder.encode(command).byteLength > 65_536)
    return "片段命令不能超过 65,536 字节。";
  return null;
}

export function snippetTerminalCommandError(command: string): MessageKey | null {
  const error = snippetCommandError(command);
  if (error !== null) return error;
  if (/[\n\t]/.test(command))
    return "此片段包含换行或制表符，请从片段库复制后手动粘贴。";
  return null;
}

export function snippetAppliesToHost(
  snippet: Snippet,
  hostId: string | null,
): boolean {
  return (
    snippet.hostIds === undefined ||
    snippet.hostIds.length === 0 ||
    (hostId !== null && snippet.hostIds.includes(hostId))
  );
}

export function visibleSnippets(
  snippets: readonly Snippet[],
  hostId: string | null,
  query: string,
  sortDirection: "asc" | "desc",
  locale: string,
): Snippet[] {
  const search = query.toLocaleLowerCase(locale);
  const collator = new Intl.Collator(locale, {
    numeric: true,
    sensitivity: "base",
  });
  return snippets
    .filter(
      (snippet) =>
        snippetAppliesToHost(snippet, hostId) &&
        [snippet.name, snippet.group, snippet.command].some((value) =>
          value.toLocaleLowerCase(locale).includes(search),
        ),
    )
    .sort((left, right) => {
      const order = collator.compare(left.name, right.name);
      return sortDirection === "asc" ? order : -order;
    });
}
