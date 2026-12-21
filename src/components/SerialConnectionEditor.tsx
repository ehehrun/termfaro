import {
  useEffect,
  useId,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Cable,
  Check,
  ChevronDown,
  RefreshCw,
} from "lucide-react";
import { ChoiceField } from "./ChoiceField";
import { LighthouseLoader } from "./LighthouseLoader";
import { useI18n } from "../I18nContext";
import type { CustomTheme } from "../appTheme";
import { ThemeSelect } from "./ThemeSelect";
import type { SerialConnection } from "../types";
import { RightDrawer } from "./RightDrawer";
import "./SerialConnectionEditor.css";

interface Props {
  active: boolean;
  profile: SerialConnection;
  editing: boolean;
  groups?: string[];
  customThemes?: readonly CustomTheme[];
  onSave(profile: SerialConnection, connect: boolean): Promise<void>;
  onClose(): void;
}

const baudRates = [
  110, 300, 600, 1200, 1800, 2400, 4800, 9600, 14400, 19200, 28800, 38400,
  57600, 115200, 230400, 460800, 921600, 1000000, 2000000,
];

export function SerialConnectionEditor({
  active,
  profile,
  editing,
  groups = [],
  customThemes = [],
  onSave,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(profile);
  const [baudRate, setBaudRate] = useState(String(profile.baudRate));
  const [baudOpen, setBaudOpen] = useState(false);
  const [activeBaudIndex, setActiveBaudIndex] = useState(-1);
  const [ports, setPorts] = useState<string[]>([]);
  const [loadingPorts, setLoadingPorts] = useState(false);
  const [portError, setPortError] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const mounted = useRef(true);
  const portsRequested = useRef(false);
  const actionInFlight = useRef(false);
  const baudControl = useRef<HTMLDivElement>(null);
  const baudInput = useRef<HTMLInputElement>(null);
  const baudOptions = useRef<HTMLDivElement>(null);
  const portListId = useId();
  const baudListId = useId();
  const groupListId = useId();
  const field = <K extends keyof SerialConnection>(
    key: K,
    value: SerialConnection[K],
  ) => setDraft((current) => ({ ...current, [key]: value }));

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (!active || portsRequested.current) return;
    portsRequested.current = true;
    void refreshPorts();
  }, [active]);

  useEffect(() => {
    if (!active || saving) {
      setBaudOpen(false);
      return;
    }
    if (!baudOpen) return;
    function dismiss(event: PointerEvent) {
      if (!baudControl.current!.contains(event.target as Node))
        setBaudOpen(false);
    }
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [active, baudOpen, saving]);

  useEffect(() => {
    if (baudOpen)
      baudOptions.current!.children[activeBaudIndex].scrollIntoView({
        block: "nearest",
      });
  }, [baudOpen, activeBaudIndex]);

  function openBaudRates(direction = 1) {
    const selected = baudRates.indexOf(Number(baudRate));
    setActiveBaudIndex(
      selected >= 0 ? selected : direction === 1 ? 0 : baudRates.length - 1,
    );
    setBaudOpen(true);
  }

  function selectBaudRate(rate: number) {
    setBaudRate(String(rate));
    setBaudOpen(false);
  }

  function baudKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229)
      return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const direction = event.key === "ArrowDown" ? 1 : -1;
      if (!baudOpen) openBaudRates(direction);
      else
        setActiveBaudIndex((index) =>
          Math.max(0, Math.min(baudRates.length - 1, index + direction)),
        );
      return;
    }
    if (!baudOpen) return;
    if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      setActiveBaudIndex(event.key === "Home" ? 0 : baudRates.length - 1);
    } else if (event.key === "Enter") {
      event.preventDefault();
      selectBaudRate(baudRates[activeBaudIndex]);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setBaudOpen(false);
    } else if (event.key === "Tab") setBaudOpen(false);
  }

  async function refreshPorts() {
    if (loadingPorts) return;
    setLoadingPorts(true);
    setPortError("");
    try {
      const available = await invoke<string[]>("list_serial_ports");
      if (mounted.current) setPorts(available);
    } catch (cause) {
      if (mounted.current)
        setPortError(t("无法读取串口列表：{error}", { error: String(cause) }));
    } finally {
      if (mounted.current) setLoadingPorts(false);
    }
  }

  async function save(connect: boolean) {
    if (actionInFlight.current) return;
    setError("");
    if (draft.name.trim() === "") {
      setError(t("请填写串口连接名称。"));
      return;
    }
    if (draft.port === "") {
      setError(t("请选择或输入串口。"));
      return;
    }
    const rate = Number(baudRate);
    if (
      !/^[0-9]+$/.test(baudRate) ||
      !Number.isInteger(rate) ||
      rate < 1 ||
      rate > 4294967295
    ) {
      setError(t("请填写有效的波特率。"));
      return;
    }
    actionInFlight.current = true;
    setSaving(true);
    try {
      await onSave({ ...draft, baudRate: rate }, connect);
      if (mounted.current) onClose();
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      actionInFlight.current = false;
      if (mounted.current) setSaving(false);
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void save(false);
  }

  return (
    <RightDrawer
      title={editing ? t("编辑串口连接") : t("新建串口连接")}
      active={active}
      preventClose={saving}
      onClose={onClose}
    >
      <form className="drawer-form serial-connection-editor" onSubmit={submit}>
        <div className="drawer-fields">
          <fieldset className="drawer-fieldset" disabled={saving}>
            <label>
              {t("名称")}
              <input
                required
                autoFocus
                value={draft.name}
                onChange={(event) => field("name", event.target.value)}
                placeholder={t("例如：开发板串口")}
                autoComplete="off"
              />
            </label>
            <label>
              {t("串口端口")}
              <span className="serial-port-control">
                <input
                  required
                  value={draft.port}
                  list={portListId}
                  onChange={(event) => field("port", event.target.value)}
                  placeholder={t("选择或输入串口")}
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  aria-busy={loadingPorts}
                />
                <button
                  type="button"
                  className="icon-button"
                  disabled={loadingPorts}
                  onClick={() => void refreshPorts()}
                  aria-label={t("刷新串口列表")}
                  title={t("刷新串口列表")}
                >
                  {loadingPorts ? (
                    <LighthouseLoader size={15} />
                  ) : (
                    <RefreshCw size={15} />
                  )}
                </button>
              </span>
              <datalist id={portListId}>
                {ports.map((port) => (
                  <option key={port} value={port} />
                ))}
              </datalist>
              {portError !== "" ? (
                <span className="form-error" role="alert">
                  {portError}
                </span>
              ) : !loadingPorts &&
                portsRequested.current &&
                ports.length === 0 ? (
                <span className="field-hint">
                  {t("尚未发现串口，可直接输入端口名称。")}
                </span>
              ) : null}
            </label>
            <div className="serial-baud-field">
              <label htmlFor={`${baudListId}-input`}>{t("波特率")}</label>
              <div
                ref={baudControl}
                className="serial-baud-control"
                onBlur={(event) => {
                  if (!event.currentTarget.contains(event.relatedTarget))
                    setBaudOpen(false);
                }}
              >
                <input
                  ref={baudInput}
                  id={`${baudListId}-input`}
                  role="combobox"
                  required
                  inputMode="numeric"
                  pattern="[0-9]+"
                  value={baudRate}
                  onChange={(event) => {
                    setBaudRate(event.target.value);
                    setActiveBaudIndex(-1);
                    setBaudOpen(false);
                  }}
                  onKeyDown={baudKeyDown}
                  aria-autocomplete="none"
                  aria-expanded={baudOpen}
                  aria-controls={baudOpen ? baudListId : undefined}
                  aria-activedescendant={
                    baudOpen ? `${baudListId}-${activeBaudIndex}` : undefined
                  }
                  autoComplete="off"
                  spellCheck={false}
                />
                <button
                  type="button"
                  className="serial-baud-toggle"
                  tabIndex={-1}
                  aria-label={t("常用波特率")}
                  title={t("常用波特率")}
                  aria-haspopup="listbox"
                  aria-expanded={baudOpen}
                  aria-controls={baudOpen ? baudListId : undefined}
                  onPointerDown={(event) => event.preventDefault()}
                  onClick={() => {
                    baudInput.current!.focus();
                    if (baudOpen) setBaudOpen(false);
                    else openBaudRates();
                  }}
                >
                  <ChevronDown size={14} />
                </button>
                {baudOpen && (
                  <div
                    ref={baudOptions}
                    className="serial-baud-options"
                    id={baudListId}
                    role="listbox"
                    aria-label={t("常用波特率")}
                  >
                    {baudRates.map((rate, index) => (
                      <button
                        key={rate}
                        id={`${baudListId}-${index}`}
                        type="button"
                        role="option"
                        tabIndex={-1}
                        aria-selected={Number(baudRate) === rate}
                        data-active={activeBaudIndex === index}
                        onPointerDown={(event) => event.preventDefault()}
                        onPointerMove={() => setActiveBaudIndex(index)}
                        onClick={() => selectBaudRate(rate)}
                      >
                        {rate}
                        {Number(baudRate) === rate && <Check size={13} />}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            </div>
            <details className="serial-advanced">
              <summary>{t("高级设置")}</summary>
              <div className="serial-advanced-fields">
                <ChoiceField
                  label={t("字符编码")}
                  value={draft.charset}
                  options={[
                    { value: "utf8", label: "UTF-8" },
                    { value: "gb18030", label: "GB18030" },
                    { value: "shiftJis", label: "Shift_JIS" },
                  ] as const}
                  onChange={(value) => field("charset", value)}
                />
                <div className="form-row">
                  <div className="serial-option-field">
                    <span>{t("数据位")}</span>
                    <div
                      className="serial-segments"
                      role="group"
                      aria-label={t("数据位")}
                    >
                      {([8, 7, 6, 5] as const).map((value) => (
                        <button
                          key={value}
                          type="button"
                          aria-pressed={draft.dataBits === value}
                          onClick={() => field("dataBits", value)}
                        >
                          {value}
                        </button>
                      ))}
                    </div>
                  </div>
                  <div className="serial-option-field">
                    <span>{t("停止位")}</span>
                    <div
                      className="serial-segments"
                      role="group"
                      aria-label={t("停止位")}
                    >
                      {([1, 2] as const).map((value) => (
                        <button
                          key={value}
                          type="button"
                          aria-pressed={draft.stopBits === value}
                          onClick={() => field("stopBits", value)}
                        >
                          {value}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>
                <div className="form-row">
                  <ChoiceField
                    label={t("流量控制")}
                    value={draft.flowControl}
                    options={[
                      { value: "none", label: t("无流控") },
                      { value: "hardware", label: "RTS/CTS" },
                      { value: "software", label: "XON/XOFF" },
                    ] as const}
                    onChange={(value) => field("flowControl", value)}
                  />
                  <ChoiceField
                    label={t("奇偶校验")}
                    value={draft.parity}
                    options={[
                      { value: "none", label: t("无校验") },
                      { value: "odd", label: t("奇校验") },
                      { value: "even", label: t("偶校验") },
                    ] as const}
                    onChange={(value) => field("parity", value)}
                  />
                </div>
                <ChoiceField
                  label={t("回车发送")}
                  value={draft.lineEnding}
                  options={[
                    { value: "cr", label: "CR" },
                    { value: "lf", label: "LF" },
                    { value: "crlf", label: "CRLF" },
                  ] as const}
                  onChange={(value) => field("lineEnding", value)}
                />
                <label className="serial-echo-option">
                  <input
                    type="checkbox"
                    checked={draft.localEcho}
                    onChange={(event) =>
                      field("localEcho", event.target.checked)
                    }
                  />
                  {t("本地回显")}
                </label>
              </div>
            </details>
            <label>
              {t("分组")}
              <input
                value={draft.group}
                onChange={(event) => field("group", event.target.value)}
                list={groups.length === 0 ? undefined : groupListId}
                placeholder={t("例如：Production")}
                autoComplete="off"
              />
              {groups.length > 0 && (
                <datalist id={groupListId}>
                  {groups.map((name) => (
                    <option key={name} value={name} />
                  ))}
                </datalist>
              )}
            </label>
            <label>
              {t("终端主题")}
              <ThemeSelect
                value={draft.theme}
                customThemes={customThemes}
                onChange={(theme) => field("theme", theme)}
              />
            </label>
            {error !== "" && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
          </fieldset>
        </div>
        <footer className="drawer-actions">
          <button
            type="button"
            className="button secondary"
            disabled={saving}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button type="submit" className="button secondary" disabled={saving}>
            {saving ? t("处理中…") : t("保存串口连接")}
          </button>
          <button
            type="button"
            className="button primary"
            disabled={saving}
            onClick={() => void save(true)}
          >
            <Cable size={14} />
            {saving ? t("处理中…") : t("保存并连接")}
          </button>
        </footer>
      </form>
    </RightDrawer>
  );
}
