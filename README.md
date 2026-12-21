![Termfaro](.github/assets/termfaro-hero.svg)

# Termfaro

一款注重隐私的 SSH 与文件传输工具，支持 macOS、Windows 和 Linux，内置 SSH 客户端，开箱即用。

- **连接**：SSH、本地终端、串口，支持密码、密钥及 2FA。
- **效率**：多标签、分屏、广播命令、命令片段与主机健康扫描。
- **传输**：左右双栏，拖拽上传与下载。
- **外观**：自定义主题、系统字体、字库导入和多语言。

数据本机加密，无账号、遥测或自动云同步。云端同步默认关闭，开启后可通过 iCloud Drive、Google Drive、OneDrive 同步文件夹或 OpenBao 手动保存加密配置快照；快照不含密码与私钥，同步口令不保存。

iOS（Swift／SwiftUI）与 Android（Kotlin／Jetpack Compose）使用独立原生工程，提供 SSH、凭据管理与 SFTP，并可扫码一次性加密导入电脑选中的主机和凭据。[移动端构建与当前范围](mobile/README.md)。

[开发说明](CONTRIBUTING.md)
