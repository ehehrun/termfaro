import assert from "node:assert/strict";
import test from "node:test";
import { isOtpPrompt } from "./sshAuthPrompt.ts";

test("明确的 OTP 标签支持客户端目标前缀与网关账号", () => {
  for (const prompt of [
    "OTP:",
    "TOTP:",
    "OTP Code:",
    "[OTP Code]:",
    "Verification code:",
    "验证码：",
    "请输入验证码：",
    "Please enter your OTP code:",
    "Enter TOTP Code:",
    "(部署 用户#qm#node@server.example) [OTP Code]:",
    "(user@domain@server.example) Verification code:",
    "(password-user@server.example) OTP:",
    "account#qm#1234-uuid [OTP Code]:",
    "domain\\account [TOTP]:",
    "  (user@server.example) OTP:  ",
  ]) {
    assert.equal(isOtpPrompt(prompt, "secret"), true, prompt);
    assert.equal(isOtpPrompt(prompt, "text"), true, prompt);
  }
});

test("确认、多因素组合、私钥口令与其他说明保持原始认证界面", () => {
  for (const prompt of [
    "Password:",
    "user-otp@server.example's password:",
    "(user@server.example) Password + OTP:",
    "Password and OTP Code:",
    "Password [OTP Code]:",
    "(user@server.example) PIN + OTP:",
    "密码与验证码：",
    "Enter passphrase for key 'OTP Code':",
    "Enter your password, then [OTP Code]:",
    "Provide your birthday, then OTP:",
    "Enter OTP Code and a reason:",
    "Password +\nOTP Code:",
    "OTP\u2028Code:",
    "Read these instructions\n[OTP Code]:",
    "OTP Code] :",
    "[OTP Code:",
    "",
  ]) {
    assert.equal(isOtpPrompt(prompt, "secret"), false, prompt);
  }
  assert.equal(isOtpPrompt("[OTP Code]:", "confirm"), false);
});
