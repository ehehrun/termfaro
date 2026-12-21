export function isOtpPrompt(
  prompt: string,
  kind: "confirm" | "secret" | "text",
): boolean {
  if (kind === "confirm") return false;
  let label = prompt.trim();
  if (/[\r\n\u2028\u2029]/u.test(label)) return false;
  label = label.replace(/^\([^()\r\n]*@[^\s()\r\n]+\)[ \t]*/u, "");
  if (/\b(?:password|passphrase|pin)\b|密码|口令/iu.test(label)) return false;
  const gateway = label.match(/^[^\s[\]()]+[ \t]+(\[[^\r\n]+\][ \t]*[:：]?)$/u);
  if (gateway !== null) label = gateway[1];
  label = label.replace(/[:：]$/u, "").trimEnd();
  if (label.startsWith("[") && label.endsWith("]"))
    label = label.slice(1, -1).trim();
  return /^(?:(?:(?:please\s+)?enter\s+(?:your\s+)?)?(?:t?otp(?:\s+code)?|verification\s+code)|(?:请输入)?验证码)$/iu.test(
    label,
  );
}
