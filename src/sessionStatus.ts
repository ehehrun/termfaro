import type { MessageKey, TranslationValues } from "./i18n";
import type { Session } from "./sessionTypes";

export function sessionStatusText(
  session: Pick<Session, "status" | "request" | "exitCode">,
  t: (key: MessageKey, values?: TranslationValues) => string,
): string {
  const { status, request, exitCode } = session;
  switch (status) {
    case "idle":
      return t(request.kind === "local" ? "待启动" : "未连接");
    case "starting":
      return t(request.kind === "local" ? "正在启动…" : "正在连接…");
    case "running":
      if (request.kind === "serial") return t("串口已连接");
      if (request.kind === "telnet" || request.kind === "vnc") return t("已连接");
      return t("进程运行中");
    case "exited":
      if (request.kind === "serial") return t("串口已关闭");
      return exitCode === undefined
        ? t("已断开")
        : t("会话已结束 · 退出码 {value0}", { value0: exitCode });
    case "error":
      return t("会话出错");
  }
}
