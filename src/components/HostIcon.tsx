import { hostIcons, type HostIconId } from "../hostIcons";
import "./HostIcon.css";

export function HostIcon({
  icon,
  size = 22,
}: {
  icon: HostIconId;
  size?: number;
}) {
  const selected = hostIcons.find((item) => item.id === icon)!;
  return (
    <span className="host-system-icon" role="img" aria-label={selected.name}>
      <img
        src={selected.src}
        alt=""
        width={size}
        height={size}
        draggable={false}
      />
    </span>
  );
}
