import {
  Box,
  Cloud,
  Code2,
  Database,
  File,
  Server,
  Settings,
  Terminal,
} from "lucide-react";

export const snippetIcons = [
  { id: "code", label: "代码", component: Code2 },
  { id: "terminal", label: "终端", component: Terminal },
  { id: "box", label: "软件包", component: Box },
  { id: "server", label: "服务器", component: Server },
  { id: "database", label: "数据库", component: Database },
  { id: "cloud", label: "云端", component: Cloud },
  { id: "file", label: "文件", component: File },
  { id: "settings", label: "设置", component: Settings },
] as const;

export function SnippetIcon({
  icon,
  size = 18,
}: {
  icon?: string;
  size?: number;
}) {
  if (icon === undefined) return <Code2 size={size} aria-hidden="true" />;
  const builtin = snippetIcons.find((choice) => choice.id === icon);
  if (builtin !== undefined) {
    const Icon = builtin.component;
    return <Icon size={size} aria-hidden="true" />;
  }
  return (
    <span
      aria-hidden="true"
      style={{
        display: "inline-flex",
        alignItems: "center",
        justifyContent: "center",
        flex: "none",
        width: size,
        height: size,
        fontSize: size,
        lineHeight: 1,
        overflow: "hidden",
        whiteSpace: "nowrap",
      }}
    >
      {icon}
    </span>
  );
}
