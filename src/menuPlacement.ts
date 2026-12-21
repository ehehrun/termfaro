interface Bounds {
  top: number;
  right: number;
  bottom: number;
}

interface Size {
  width: number;
  height: number;
}

export function placeAnchoredMenu(anchor: Bounds, menu: Size, viewport: Size) {
  const margin = 8;
  const gap = 5;
  const maxWidth = Math.max(0, viewport.width - margin * 2);
  const width = Math.min(menu.width, maxWidth);
  const below = Math.max(0, viewport.height - margin - anchor.bottom - gap);
  const above = Math.max(0, anchor.top - margin - gap);
  const openBelow = menu.height <= below || below >= above;
  const maxHeight = openBelow ? below : above;
  const height = Math.min(menu.height, maxHeight);
  return {
    left: Math.max(
      margin,
      Math.min(anchor.right - width, viewport.width - margin - width),
    ),
    top: Math.max(
      margin,
      Math.min(
        openBelow ? anchor.bottom + gap : anchor.top - gap - height,
        viewport.height - margin - height,
      ),
    ),
    maxWidth,
    maxHeight,
  };
}
