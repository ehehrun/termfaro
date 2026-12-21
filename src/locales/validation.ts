export const validationEnglish = {
  "端口必须是 1–65535 之间的整数。":
    "The port must be an integer from 1 to 65535.",
  "请输入有效的主机名或 IP 地址。": "Enter a valid hostname or IP address.",
  "主机地址只能包含字母、数字、点、下划线或连字符。":
    "Host addresses may contain letters, numbers, dots, underscores and hyphens.",
  "IPv6 地址或网络接口标识无效。":
    "The IPv6 address or network interface identifier is invalid.",
  "IPv6 地址无效，请使用方括号，例如 deploy@[::1]:22。":
    "The IPv6 address is invalid. Use brackets, for example deploy@[::1]:22.",
  "连接内容过长或包含控制字符。":
    "The connection input is too long or contains control characters.",
  "请输入已保存的主机名称或 user@hostname。":
    "Enter a saved host name or user@hostname.",
  "有多个同名或同地址主机，请在主机列表中明确选择。":
    "Multiple hosts match this name or address. Select one in the host list.",
  "仅支持 SSH 连接地址，格式为 ssh://user@hostname:22。":
    "Only SSH addresses are supported, in the form ssh://user@hostname:22.",
  "请输入连接地址；用户名中的空格请使用 SSH URI 编码，例如 ssh://Alice%20Smith@host。":
    "Enter a connection address. Encode username spaces in an SSH URI, for example ssh://Alice%20Smith@host.",
  "SSH URI 不能包含查询参数或片段；用户名中的 ? 和 # 请使用百分号编码。":
    "SSH URIs cannot contain queries or fragments. Percent-encode ? and # in usernames.",
  "连接地址不能包含路径或远程命令。":
    "Connection addresses cannot contain paths or remote commands.",
  "SSH URI 用户名中的 @ 请使用 %40 编码。":
    "Encode @ in SSH URI usernames as %40.",
  "SSH 地址中的用户名编码无效。":
    "The username encoding in the SSH address is invalid.",
  "请勿在连接地址中填写密码；登录密码将在终端中输入。":
    "Do not include a password in the connection address. Enter it in the terminal when prompted.",
  "新连接需要明确的用户名，例如 deploy@hostname:22。":
    "New connections require a username, for example deploy@hostname:22.",
  "用户名不能超过 256 字节或包含控制字符。":
    "Usernames cannot exceed 256 bytes or contain control characters.",
  "主机地址不能包含查询参数或片段。":
    "Host addresses cannot contain queries or fragments.",
  "IPv6 地址需要完整的方括号，例如 deploy@[::1]:22。":
    "IPv6 addresses require complete brackets, for example deploy@[::1]:22.",
  "SSH 地址中的 IPv6 编码无效。":
    "The IPv6 encoding in the SSH address is invalid.",
  "IPv6 方括号后只能填写 :端口。": "Only :port may follow IPv6 brackets.",
  "IPv6 地址请使用方括号，例如 deploy@[2001:db8::1]:22。":
    "Use brackets around IPv6 addresses, for example deploy@[2001:db8::1]:22.",
} as const;
