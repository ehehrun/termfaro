import {
  useLayoutEffect,
  useRef,
  type MouseEvent,
  type ReactNode,
} from "react";
import "./Modal.css";

interface Props {
  children: ReactNode;
  onClose(): void;
  preventClose?: boolean;
  labelledBy?: string;
  describedBy?: string;
  className?: string;
  open?: boolean;
}

function isBackdrop(event: MouseEvent<HTMLDialogElement>) {
  if (event.target !== event.currentTarget) return false;
  const bounds = event.currentTarget.getBoundingClientRect();
  return (
    event.clientX < bounds.left ||
    event.clientX > bounds.right ||
    event.clientY < bounds.top ||
    event.clientY > bounds.bottom
  );
}

export function Modal({
  children,
  onClose,
  preventClose = false,
  labelledBy,
  describedBy,
  className = "",
  open = true,
}: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const backdropPress = useRef(false);

  useLayoutEffect(() => {
    backdropPress.current = false;
    if (!open) return;
    const dialog = ref.current!;
    dialog.showModal();
    const initialField = dialog.querySelector<HTMLElement>(
      "input:not(:disabled), textarea:not(:disabled), select:not(:disabled)",
    );
    if (initialField) initialField.focus();
    return () => dialog.close();
  }, [open]);

  return (
    <dialog
      ref={ref}
      className={`native-modal ${className}`}
      aria-labelledby={labelledBy}
      aria-describedby={describedBy}
      onKeyDown={(event) => event.stopPropagation()}
      onCancel={(event) => {
        event.preventDefault();
        event.stopPropagation();
        if (!preventClose) onClose();
      }}
      onPointerDown={(event) => {
        backdropPress.current = isBackdrop(event);
      }}
      onPointerCancel={() => {
        backdropPress.current = false;
      }}
      onClick={(event) => {
        const startedOnBackdrop = backdropPress.current;
        backdropPress.current = false;
        if (startedOnBackdrop && !preventClose && isBackdrop(event)) onClose();
      }}
    >
      {children}
    </dialog>
  );
}
