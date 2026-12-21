import type { MessageKey } from "./i18n";
import { newHost, type Host } from "./types.ts";

type TranslateMessage = (message: MessageKey) => string;

function parsePort(value: string, t: TranslateMessage): number {
  if (!/^\d+$/.test(value))
    throw new Error(t("端口必须是 1–65535 之间的整数。"));
  const port = Number(value);
  if (!Number.isInteger(port) || port < 1 || port > 65535)
    throw new Error(t("端口必须是 1–65535 之间的整数。"));
  return port;
}

function validateHostname(
  hostname: string,
  ipv6: boolean,
  t: TranslateMessage,
) {
  if (!hostname || hostname.length > 253 || hostname.startsWith("-"))
    throw new Error(t("请输入有效的主机名或 IP 地址。"));
  if (!ipv6) {
    if (!/^[a-zA-Z0-9._-]+$/.test(hostname))
      throw new Error(t("主机地址只能包含字母、数字、点、下划线或连字符。"));
    return;
  }
  const [address, scope, extra] = hostname.split("%");
  if (
    !address.includes(":") ||
    !/^[0-9a-fA-F:.]+$/.test(address) ||
    extra !== undefined ||
    (scope !== undefined && !/^[a-zA-Z0-9._-]+$/.test(scope))
  )
    throw new Error(t("IPv6 地址或网络接口标识无效。"));
  try {
    new URL(`ssh://[${address}]`);
  } catch {
    throw new Error(t("IPv6 地址无效，请使用方括号，例如 deploy@[::1]:22。"));
  }
}

export function parseQuickConnect(
  input: string,
  hosts: Host[],
  t: TranslateMessage = (message) => message,
): Host {
  if (input.length > 2048 || /\p{Cc}/u.test(input))
    throw new Error(t("连接内容过长或包含控制字符。"));
  const target = input.trim();
  if (!target) throw new Error(t("请输入已保存的主机名称或 user@hostname。"));

  const matches = hosts.filter(
    (host) => host.name === target || host.hostname === target,
  );
  if (matches.length > 1)
    throw new Error(t("有多个同名或同地址主机，请在主机列表中明确选择。"));
  if (matches.length === 1) return matches[0];

  const uri = /^ssh:\/\//i.test(target);
  if (!uri && target.includes("://"))
    throw new Error(t("仅支持 SSH 连接地址，格式为 ssh://user@hostname:22。"));
  if (/\s/.test(target))
    throw new Error(
      t(
        "请输入连接地址；用户名中的空格请使用 SSH URI 编码，例如 ssh://Alice%20Smith@host。",
      ),
    );
  if (uri && /[?#]/.test(target))
    throw new Error(
      t("SSH URI 不能包含查询参数或片段；用户名中的 ? 和 # 请使用百分号编码。"),
    );
  let authority = uri ? target.slice(6) : target;
  if (uri && authority.endsWith("/")) authority = authority.slice(0, -1);
  if (authority.includes("/"))
    throw new Error(t("连接地址不能包含路径或远程命令。"));

  const separator = authority.lastIndexOf("@");
  let username = separator === -1 ? "" : authority.slice(0, separator);
  const endpoint = authority.slice(separator + 1);
  if (uri) {
    if (username.includes("@"))
      throw new Error(t("SSH URI 用户名中的 @ 请使用 %40 编码。"));
    try {
      username = decodeURIComponent(username);
    } catch {
      throw new Error(t("SSH 地址中的用户名编码无效。"));
    }
  }
  if (username.includes(":"))
    throw new Error(t("请勿在连接地址中填写密码；登录密码将在终端中输入。"));
  if (!username)
    throw new Error(t("新连接需要明确的用户名，例如 deploy@hostname:22。"));
  if (
    new TextEncoder().encode(username).length > 256 ||
    /\p{Cc}/u.test(username)
  )
    throw new Error(t("用户名不能超过 256 字节或包含控制字符。"));

  if (/[?#]/.test(endpoint))
    throw new Error(t("主机地址不能包含查询参数或片段。"));
  let hostname: string;
  let port = 22;
  const ipv6 = endpoint.startsWith("[");
  if (ipv6) {
    const closingBracket = endpoint.indexOf("]");
    if (closingBracket === -1)
      throw new Error(t("IPv6 地址需要完整的方括号，例如 deploy@[::1]:22。"));
    hostname = endpoint.slice(1, closingBracket);
    if (uri) {
      try {
        hostname = decodeURIComponent(hostname);
      } catch {
        throw new Error(t("SSH 地址中的 IPv6 编码无效。"));
      }
    }
    const suffix = endpoint.slice(closingBracket + 1);
    if (suffix) {
      if (!suffix.startsWith(":"))
        throw new Error(t("IPv6 方括号后只能填写 :端口。"));
      port = parsePort(suffix.slice(1), t);
    }
  } else {
    const segments = endpoint.split(":");
    if (segments.length > 2)
      throw new Error(
        t("IPv6 地址请使用方括号，例如 deploy@[2001:db8::1]:22。"),
      );
    hostname = segments[0];
    if (segments.length === 2) port = parsePort(segments[1], t);
  }
  validateHostname(hostname, ipv6, t);

  const host = newHost();
  host.name = target;
  host.hostname = hostname;
  host.username = username;
  host.port = port;
  return host;
}
