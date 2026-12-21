export type TerminalHistoryReport =
  | { type: "available" }
  | { type: "command"; command: string };

const maximumCommandBytes = 32768;
const utf8 = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export function parseTerminalHistory(
  data: string,
  nonce: string,
): TerminalHistoryReport | null {
  if (nonce === "" || data.length > maximumCommandBytes * 4 + nonce.length + 3)
    return null;
  if (data === "P;TermfaroHistory=1;" + nonce) return { type: "available" };
  const suffix = ";" + nonce;
  if (!data.startsWith("E;") || !data.endsWith(suffix)) return null;
  const body = utf8.encode(data.slice(2, -suffix.length));
  const decoded = new Uint8Array(Math.min(body.length, maximumCommandBytes));
  let length = 0;
  for (let index = 0; index < body.length; index += 1) {
    let value = body[index];
    if (value === 0x5c) {
      const escape = body[++index];
      if (escape === 0x5c) value = 0x5c;
      else if (escape === 0x78 && index + 2 < body.length) {
        const hex = String.fromCharCode(body[index + 1], body[index + 2]);
        if (!/^[0-9a-f]{2}$/iu.test(hex)) return null;
        value = Number.parseInt(hex, 16);
        index += 2;
      } else return null;
    } else if (value < 0x20 || value === 0x7f || value === 0x3b) return null;
    if (value === 0 || length === maximumCommandBytes) return null;
    decoded[length++] = value;
  }
  if (length === 0) return null;
  try {
    return {
      type: "command",
      command: decoder.decode(decoded.subarray(0, length)),
    };
  } catch {
    return null;
  }
}
