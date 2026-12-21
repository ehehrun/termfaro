import { useI18n } from "../I18nContext";
import { useLayoutEffect, useRef, useState } from "react";
import "./SessionTitleEditor.css";
interface Props {
  initialTitle: string;
  onConfirm(title: string): void;
  onCancel(reason: "escape" | "blur"): void;
}
export function SessionTitleEditor({
  initialTitle,
  onConfirm,
  onCancel,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(initialTitle);
  const input = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    input.current!.focus({ preventScroll: true });
    input.current!.select();
    input.current!.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, []);
  return (
    <input
      ref={input}
      className="session-title-editor"
      data-session-title-editor
      type="text"
      aria-label={t("会话名称")}
      maxLength={160}
      autoComplete="off"
      autoCapitalize="off"
      spellCheck={false}
      value={draft}
      onChange={(event) => {
        event.stopPropagation();
        setDraft(event.target.value);
      }}
      onPointerDown={(event) => event.stopPropagation()}
      onClick={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.stopPropagation()}
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === "Enter") {
          if (
            event.nativeEvent.isComposing ||
            event.nativeEvent.keyCode === 229
          )
            return;
          event.preventDefault();
          onConfirm(draft);
        } else if (event.key === "Escape") {
          event.preventDefault();
          onCancel("escape");
        }
      }}
      onKeyUp={(event) => event.stopPropagation()}
      onBlur={() => onCancel("blur")}
    />
  );
}
