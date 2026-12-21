import { Bookmark, Cloud, Code2, Database, Folder, Server } from "lucide-react";
import type { GroupIcon } from "./types";

const icons = {
  folder: Folder,
  server: Server,
  database: Database,
  cloud: Cloud,
  code: Code2,
  bookmark: Bookmark,
};

export function HostGroupIcon({
  name,
  size = 16,
  color,
}: {
  name: GroupIcon;
  size?: number;
  color?: string;
}) {
  const Icon = icons[name];
  return <Icon size={size} color={color} aria-hidden="true" />;
}
