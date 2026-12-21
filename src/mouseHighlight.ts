export interface MouseHighlightSettings {
  enabled: boolean;
  color: string;
  opacity: number;
  size?: number;
}

export const defaultMouseHighlight: MouseHighlightSettings = {
  enabled: false,
  color: "#facc15",
  opacity: 0.7,
  size: 32,
};
