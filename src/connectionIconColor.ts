const colors = [
  "#2563eb",
  "#0f766e",
  "#15803d",
  "#be5707",
  "#dc2626",
  "#db2777",
  "#7c3aed",
  "#4f46e5",
] as const;

export function connectionIconColor(id: string): string {
  let hash = 0;
  for (let index = 0; index < id.length; index++)
    hash = (Math.imul(hash, 31) + id.charCodeAt(index)) | 0;
  return colors[(hash >>> 0) % colors.length];
}
