import { useId, useRef, useState } from "react";
import { CalendarPlus, Check, History } from "lucide-react";
import { useI18n } from "../I18nContext";
import type { ConnectionSortField } from "../connectionSort";
import { isImeKeyEvent } from "../terminalKeyboard";
import { CardMenu } from "./CardMenu";

const fieldIcons = {
  createdAt: <CalendarPlus size={15} aria-hidden="true" />,
  lastUsedAt: <History size={15} aria-hidden="true" />,
};

export function ConnectionSortMenu({
  field,
  onChange,
}: {
  field: ConnectionSortField;
  onChange(field: ConnectionSortField): void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const label = t("排序方式");
  const fieldLabels = {
    createdAt: t("创建时间"),
    lastUsedAt: t("最后使用时间"),
  };
  const description = `${label} · ${fieldLabels[field]}`;

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="icon-button host-sort-field"
        aria-label={description}
        title={description}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => setOpen((current) => !current)}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" && !isImeKeyEvent(event.nativeEvent)) {
            event.preventDefault();
            setOpen(true);
          }
        }}
      >
        {fieldIcons[field]}
      </button>
      {open && (
        <CardMenu
          anchor={trigger}
          id={menuId}
          label={label}
          onClose={() => setOpen(false)}
        >
          {(["createdAt", "lastUsedAt"] as const).map((value) => (
            <button
              key={value}
              type="button"
              role="menuitemradio"
              aria-checked={field === value}
              tabIndex={-1}
              onClick={() => {
                onChange(value);
                setOpen(false);
                trigger.current!.focus({ preventScroll: true });
              }}
            >
              {fieldIcons[value]}
              {fieldLabels[value]}
              {field === value && (
                <Check size={14} style={{ marginLeft: "auto" }} aria-hidden="true" />
              )}
            </button>
          ))}
        </CardMenu>
      )}
    </>
  );
}
