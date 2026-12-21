import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { useI18n } from "../I18nContext";
import type { MouseHighlightSettings as Settings } from "../mouseHighlight";
import "./MouseHighlightSettings.css";

interface Props {
  value: Settings;
  supported: boolean;
  disabled: boolean;
  onSave(settings: Settings): Promise<void>;
  onError(error: unknown): void;
}

export function MouseHighlightSettings({ value, supported, disabled, onSave, onError }: Props) {
  const { t } = useI18n();
  const titleId = useId();
  const [draft, setDraft] = useState(value);
  const [saving, setSaving] = useState(false);
  const [applied, setApplied] = useState(false);
  const [error, setError] = useState("");
  const draftRef = useRef(value);
  const pending = useRef<Settings | null>(null);
  const saveRef = useRef(onSave);
  saveRef.current = onSave;
  const errorRef = useRef(onError);
  errorRef.current = onError;
  const inFlight = useRef(false);
  const mounted = useRef(true);
  const unavailable = disabled || !supported;

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (inFlight.current) return;
    if (draftRef.current !== value) setApplied(false);
    draftRef.current = value;
    setDraft(value);
    setError("");
  }, [value]);

  function update<K extends keyof Settings>(key: K, next: Settings[K]) {
    if (unavailable || Object.is(draftRef.current[key], next)) return;
    const settings = { ...draftRef.current, [key]: next };
    draftRef.current = settings;
    setDraft(settings);
    setApplied(false);
    setError("");
    if (
      !/^#[0-9a-fA-F]{6}$/.test(settings.color) ||
      !Number.isFinite(settings.opacity) ||
      settings.opacity < 0 || settings.opacity > 1
    ) {
      pending.current = null;
      setError(t("颜色需为 #RRGGBB，透明度需在 0–1 之间。"));
      return;
    }
    const size = settings.size ?? 32;
    if (!Number.isInteger(size) || size < 16 || size > 96) {
      pending.current = null;
      setError(t("高亮大小需为 16–96 之间的整数。"));
      return;
    }
    pending.current = settings;
    void save();
  }

  async function save() {
    if (inFlight.current) return;
    inFlight.current = true;
    setSaving(true);
    try {
      while (pending.current !== null) {
        const settings = pending.current;
        pending.current = null;
        try {
          await saveRef.current(settings);
          if (mounted.current && draftRef.current === settings) {
            setError("");
            setApplied(true);
          }
        } catch (cause) {
          if (mounted.current) setError(String(cause));
          else errorRef.current(cause);
        }
      }
    } finally {
      inFlight.current = false;
      if (mounted.current) setSaving(false);
    }
  }

  return (
    <section
      className="storage-section mouse-highlight-settings"
      aria-labelledby={titleId}
    >
      <div className="mouse-highlight-heading">
        <h3 id={titleId}>{t("鼠标高亮模式")}</h3>
        <input
          type="checkbox"
          role="switch"
          aria-labelledby={titleId}
          checked={draft.enabled}
          disabled={unavailable}
          onChange={(event) => update("enabled", event.currentTarget.checked)}
        />
      </div>
      <p className="small muted">
        {supported
          ? t("在整个桌面显示圆形鼠标高亮，切换应用后仍生效。")
          : t("仅支持 macOS 全桌面鼠标高亮。")}
      </p>
      <fieldset
        className="mouse-highlight-controls"
        disabled={unavailable}
      >
        <label className="mouse-highlight-color">
          {t("高亮颜色")}
          <span>
            <input
              type="color"
              value={draft.color}
              onChange={(event) => update("color", event.currentTarget.value)}
            />
            <span
              className="mouse-highlight-sample"
              aria-hidden="true"
              style={{ backgroundColor: draft.color, opacity: draft.opacity }}
            />
          </span>
        </label>
        <label className="mouse-highlight-range">
          {t("透明度")}
          <span>
            <input
              type="range"
              name="opacity"
              min={0}
              max={1}
              step={0.05}
              value={draft.opacity}
              onChange={(event) =>
                update("opacity", Number(event.currentTarget.value))}
            />
            <output>{draft.opacity.toFixed(2)}</output>
          </span>
        </label>
        <label className="mouse-highlight-range">
          {t("大小")}
          <span>
            <input
              type="range"
              name="size"
              min={16}
              max={96}
              step={2}
              value={draft.size ?? 32}
              onChange={(event) =>
                update("size", Number(event.currentTarget.value))}
            />
            <output>{draft.size ?? 32} pt</output>
          </span>
        </label>
      </fieldset>
      {error !== "" && (
        <p className="form-error" role="alert">{error}</p>
      )}
      {(saving || applied) && error === "" && (
        <p className="storage-save-status" role="status">
          {saving ? t("保存中…") : t("已保存")}
        </p>
      )}
    </section>
  );
}
