export const securityEnglish = {
  旧版数据: "Legacy data",
  "旧文件完整保留在原目录。可按需导入旧主机、命令片段、端口转发与凭据；当前记录不会被覆盖。":
    "Original files remain intact. Optionally import legacy hosts, snippets, port forwarding and credentials without overwriting current records.",
  导入旧连接与凭据: "Import legacy connections and credentials",
  "正在导入…": "Importing…",
  "仅在导入时请求旧钥匙串密钥；取消或失败不影响当前使用。":
    "The old keychain key is requested only during import. Cancelling or failing does not interrupt current use.",
  "旧数据已导入，但刷新界面失败：{error}":
    "Legacy data was imported, but the interface could not refresh: {error}",
  "旧连接与凭据已导入，原文件仍保留。":
    "Legacy connections and credentials imported. Original files are retained.",
  "导入未完成，请重新读取凭据确认当前内容。":
    "Import did not complete. Read credentials again to check their current contents.",
  无法打开本地数据: "Unable to open local data",
  "Termfaro 已启用应用主密码。解锁一次后即可使用主机、凭据与配置。":
    "Termfaro is protected by an app master password. Unlock once to access hosts, credentials and settings.",
  "本地数据暂时无法打开。请重新检查，或在系统设置中查看保存目录与应用安全。":
    "Local data could not be opened. Check again, or review the data location and app security in System Settings.",
  "正在检查…": "Checking…",
  "数据目录已切换。": "Data directory switched.",
  "本机自动加密保存，直接添加和使用。应用访问保护在系统设置中统一管理。":
    "Saved with automatic local encryption, ready to add and use. App access protection is managed in System Settings.",
  "可在系统设置中管理应用安全和数据保存位置。":
    "Manage app security and the data location in System Settings.",
  "由应用统一加密保存。": "Encrypted and saved by the app.",
  "当前外观设置立即生效，应用解锁后自动加密保存。":
    "Appearance changes apply immediately and are saved encrypted when the app is unlocked.",
  "无法读取凭据：{error}": "Unable to read credentials: {error}",
  重新读取凭据: "Retry reading credentials",
  "正在读取凭据…": "Reading credentials…",
} as const;
