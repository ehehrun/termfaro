import { useId, useLayoutEffect, useRef, useState } from "react";
import { RadioTower, Send, X } from "lucide-react";
import { useI18n } from "../I18nContext";
import {
  broadcastCommandControls,
  broadcastCommandError,
} from "../broadcastCommand";
import type { Session } from "../sessionTypes";
import { isImeKeyEvent } from "../terminalKeyboard";
import { Modal } from "./Modal";
import "./BroadcastCommandPanel.css";

interface Props {
  active: boolean;
  sending: boolean;
  targets: Session[];
  onSend(command: string, keys: string[]): Promise<void>;
  onClose(): void;
}

export function BroadcastCommandPanel({
  active,
  sending: batchSending,
  targets,
  onSend,
  onClose,
}: Props) {
  const { t } = useI18n();
  const id = useId();
  const [command, setCommand] = useState("");
  const [selectedKeys, setSelectedKeys] = useState(() =>
    targets.map((session) => session.key),
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const sendInFlight = useRef(false);
  const mounted = useRef(false);
  const targetKeys = new Set(targets.map((session) => session.key));
  const selected = selectedKeys.filter((key) => targetKeys.has(key));
  const busy = batchSending || submitting;

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useLayoutEffect(() => {
    setSelectedKeys((current) => {
      const next = current.filter((key) =>
        targets.some((session) => session.key === key),
      );
      return next.length === current.length ? current : next;
    });
  }, [targets]);

  async function send() {
    if (!active || batchSending || sendInFlight.current) return;
    if (selected.length < 2) {
      setError(t("请选择至少两个 SSH 会话。"));
      return;
    }
    const commandError = broadcastCommandError(command);
    if (commandError !== null) {
      setError(t(commandError));
      return;
    }
    sendInFlight.current = true;
    setSubmitting(true);
    setError("");
    try {
      await onSend(command, selected);
      if (mounted.current) setCommand("");
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      sendInFlight.current = false;
      if (mounted.current) setSubmitting(false);
    }
  }

  return (
    <Modal
      className="broadcast-command-panel"
      open={active}
      onClose={onClose}
      labelledBy={`${id}-title`}
      describedBy={`${id}-description`}
    >
      <div className="broadcast-command-content">
        <header className="broadcast-command-heading">
          <div>
            <RadioTower size={16} aria-hidden="true" />
            <h2 id={`${id}-title`}>{t("广播命令")}</h2>
          </div>
          <button
            type="button"
            className="icon-button"
            onClick={onClose}
            aria-label={t("关闭")}
            title={t("关闭")}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </header>
        <p id={`${id}-description`} className="broadcast-command-description">
          {t("请先完成各终端登录，并确认都在空白命令行。")}
        </p>
        <div className="broadcast-command-entry">
          <input
            type="text"
            value={command}
            aria-label={t("输入单行命令")}
            placeholder={t("输入单行命令")}
            disabled={!active || busy}
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            onChange={(event) => {
              const value = event.target.value;
              if (broadcastCommandControls.test(value)) {
                setError(t("命令只能包含一行，不能包含控制字符。"));
                return;
              }
              setCommand(value);
              setError("");
            }}
            onPaste={(event) => {
              if (
                broadcastCommandControls.test(
                  event.clipboardData.getData("text/plain"),
                )
              ) {
                event.preventDefault();
                setError(t("命令只能包含一行，不能包含控制字符。"));
              }
            }}
            onDrop={(event) => {
              if (
                broadcastCommandControls.test(
                  event.dataTransfer.getData("text/plain"),
                )
              ) {
                event.preventDefault();
                setError(t("命令只能包含一行，不能包含控制字符。"));
              }
            }}
            onKeyDown={(event) => {
              if (event.key !== "Enter" || isImeKeyEvent(event.nativeEvent))
                return;
              event.preventDefault();
              if (!event.repeat) void send();
            }}
          />
          <button
            type="button"
            className="button primary small"
            disabled={
              !active || busy || selected.length < 2 || command.trim() === ""
            }
            onKeyDown={(event) => {
              if (event.key === "Enter" && event.repeat) event.preventDefault();
            }}
            onClick={(event) => {
              if (event.detail <= 1) void send();
            }}
          >
            <Send size={14} aria-hidden="true" />
            {busy ? t("发送中…") : t("发送命令")}
          </button>
        </div>
        <fieldset
          className="broadcast-command-targets"
          disabled={!active || busy}
        >
          <legend>{t("目标会话")}</legend>
          <div>
            {targets.map((session, index) => (
              <label key={session.key} title={session.title}>
                <input
                  type="checkbox"
                  checked={selected.includes(session.key)}
                  onChange={(event) => {
                    const checked = event.target.checked;
                    setSelectedKeys((current) =>
                      checked
                        ? [...current, session.key]
                        : current.filter((key) => key !== session.key),
                    );
                    setError("");
                  }}
                />
                <span>
                  {index + 1}. {session.title}
                </span>
              </label>
            ))}
          </div>
        </fieldset>
        {busy && (
          <p className="broadcast-command-description" role="status">
            {t("关闭面板不会取消已开始的发送。")}
          </p>
        )}
        {error !== "" && (
          <p className="form-error broadcast-command-error" role="alert">
            {error}
          </p>
        )}
      </div>
    </Modal>
  );
}
