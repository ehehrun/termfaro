import {
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { placeAnchoredMenu } from "../menuPlacement";

const enabledMenuItems =
  'button:is([role="menuitem"], [role="menuitemradio"]):not(:disabled)';

interface Props {
  anchor: RefObject<HTMLElement | null>;
  point?: { x: number; y: number };
  id: string;
  label: string;
  onClose(): void;
  children: ReactNode;
}

function focusItem(menu: HTMLDivElement, item: HTMLButtonElement) {
  item.focus({ preventScroll: true });
  const bounds = menu.getBoundingClientRect();
  const itemBounds = item.getBoundingClientRect();
  const top = bounds.top + menu.clientTop;
  const bottom = top + menu.clientHeight;
  if (itemBounds.top < top) menu.scrollTop -= top - itemBounds.top;
  else if (itemBounds.bottom > bottom)
    menu.scrollTop += itemBounds.bottom - bottom;
}

export function CardMenu({ anchor, point, id, label, onClose, children }: Props) {
  const menu = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const restoreFocus = useRef(false);
  const focused = useRef(false);
  const [position, setPosition] = useState<ReturnType<
    typeof placeAnchoredMenu
  > | null>(null);

  useLayoutEffect(() => {
    let active = true;
    const element = menu.current!;
    const trigger = anchor.current!;
    function measure() {
      if (!active) return;
      const bounds = trigger.getBoundingClientRect();
      if (
        bounds.width === 0 ||
        bounds.height === 0 ||
        bounds.bottom <= 0 ||
        bounds.top >= window.innerHeight ||
        bounds.right <= 0 ||
        bounds.left >= window.innerWidth
      ) {
        close.current();
        return;
      }
      const measured = element.getBoundingClientRect();
      const next = placeAnchoredMenu(
        point === undefined
          ? bounds
          : { top: point.y, bottom: point.y, right: point.x + measured.width },
        {
          width: measured.width,
          height:
            element.scrollHeight + element.offsetHeight - element.clientHeight,
        },
        { width: window.innerWidth, height: window.innerHeight },
      );
      setPosition((previous) =>
        previous !== null &&
        previous.left === next.left &&
        previous.top === next.top &&
        previous.maxWidth === next.maxWidth &&
        previous.maxHeight === next.maxHeight
          ? previous
          : next,
      );
    }
    function scroll(event: Event) {
      if (event.target instanceof Node && element.contains(event.target))
        return;
      close.current();
    }
    function blur() {
      close.current();
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("blur", blur);
    return () => {
      active = false;
      observer.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", scroll, true);
      window.removeEventListener("blur", blur);
      if (
        restoreFocus.current &&
        element.contains(document.activeElement) &&
        trigger.isConnected
      )
        trigger.focus({ preventScroll: true });
    };
  }, [anchor, point]);

  useLayoutEffect(() => {
    if (position === null || focused.current) return;
    focused.current = true;
    const element = menu.current!;
    const first = element.querySelector<HTMLButtonElement>(enabledMenuItems);
    if (first === null) element.focus({ preventScroll: true });
    else focusItem(element, first);
  }, [position]);

  function dismiss(returnFocus: boolean) {
    restoreFocus.current = returnFocus;
    close.current();
  }

  return (
    <>
      <div
        className="menu-dismiss"
        onClick={() => dismiss(false)}
        onContextMenu={(event) => {
          event.preventDefault();
          event.stopPropagation();
          dismiss(false);
        }}
      />
      <div
        ref={menu}
        id={id}
        role="menu"
        aria-label={label}
        tabIndex={-1}
        className="dropdown-menu card-dropdown-menu"
        style={
          position === null
            ? { left: 0, top: 0, visibility: "hidden" }
            : position
        }
        onKeyDown={(event) => {
          event.stopPropagation();
          if (
            event.nativeEvent.isComposing ||
            event.nativeEvent.keyCode === 229
          )
            return;
          if (event.key === "Escape" || event.key === "Tab") {
            event.preventDefault();
            dismiss(true);
            return;
          }
          if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key))
            return;
          event.preventDefault();
          const items = [
            ...event.currentTarget.querySelectorAll<HTMLButtonElement>(
              enabledMenuItems,
            ),
          ];
          if (items.length === 0) return;
          const current = items.indexOf(
            document.activeElement as HTMLButtonElement,
          );
          const next =
            event.key === "Home"
              ? 0
              : event.key === "End"
                ? items.length - 1
                : (current +
                    (event.key === "ArrowDown" ? 1 : -1) +
                    items.length) %
                  items.length;
          focusItem(event.currentTarget, items[next]);
        }}
      >
        {children}
      </div>
    </>
  );
}
