import { Ellipsis } from "lucide-react";
import { useI18n } from "../I18nContext";
import { HostGroupIcon } from "../groupIcons";
import type { HostGroup } from "../types";
import "./HostGroupCards.css";

interface Props {
  groups: readonly string[];
  metadata: readonly HostGroup[];
  counts: ReadonlyMap<string, number>;
  view: "grid" | "list";
  disabled: boolean;
  onOpen(name: string): void;
  onEdit(name: string): void;
}

export function HostGroupCards({
  groups,
  metadata,
  counts,
  view,
  disabled,
  onOpen,
  onEdit,
}: Props) {
  const { t } = useI18n();
  const byName = new Map(metadata.map((group) => [group.name, group]));
  return (
    <ul className={`host-group-cards ${view}`} aria-label={t("主机分组")}>
      {groups.map((name) => {
        const group = byName.get(name);
        return (
          <li className="host-group-card" data-host-group={name} key={name}>
            <button
              className="host-group-open"
              type="button"
              onClick={() => onOpen(name)}
            >
              <span className="host-group-card-icon">
                <HostGroupIcon
                  name={group === undefined ? "folder" : group.icon}
                  color={group?.color}
                  size={20}
                />
              </span>
              <span className="host-group-card-copy">
                <strong title={name}>{name}</strong>
                <span>
                  {counts.get(name) ?? 0} {t("个连接")}
                </span>
              </span>
            </button>
            <button
              className="icon-button host-group-edit"
              type="button"
              aria-label={t("编辑分组 {name}", { name })}
              disabled={disabled}
              onClick={() => onEdit(name)}
            >
              <Ellipsis size={16} />
            </button>
          </li>
        );
      })}
    </ul>
  );
}
