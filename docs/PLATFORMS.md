# 平台能力

桌面端使用 Rust、Tauri 2 和系统 WebView；iOS、Android 使用独立原生客户端。桌面打包入口和产物见 [开发说明](../CONTRIBUTING.md#打包)。

## 桌面首次显示

主窗口在首次主题及启动界面就绪前隐藏，随后以匹配的文档、原生背景显示；加锁空间先以系统外观显示解锁入口。应用内启动失败会显示错误界面。macOS、Windows 在 WebView 可用前的原生致命启动错误使用现有原生错误框，Linux 此阶段保留 stderr 诊断，避免引入额外系统工具依赖。

启动时序、背景更新竞争和原生窗口状态通过非可视化测试检查；本次构建平台为 Apple Silicon macOS，未做 Windows/Linux 实机或屏幕闪屏观感验证。

## 附近 Apple 设备扫码传输

Mac/iOS 使用公开 Network.framework peer-to-peer 与 Bonjour，在附近无需同一 Wi‑Fi；iOS 16、macOS 13 的最低版本保持不变。用户在新版 iOS App 扫码后才发现对应一次性服务。两端需开启 Wi‑Fi、允许本地网络访问，且保持在近距离。Windows/Linux/Android 继续使用既有 LAN v1 路径，不自动切换传输方式；这不是异地互联网中继。

macOS 验证了真实 Network.framework 回环读写、错误及取消、Rust/Swift Bonjour 发现、v1/v2 加密与导入回执；iPhoneOS 编译验证包含真实 Bonjour 隐私声明。未做 GUI 验证或真实跨设备 AWDL 无线测试。iOS 更新是新二维码可用的前提，未签名 IPA 仍需签名才能安装。

## JumpServer 交互菜单复用

macOS/Linux 桌面使用内置 OpenSSH ControlMaster，为每个标签创建独立 PTY 会话通道。Windows 内置 Win32-OpenSSH 不支持客户端 ControlMaster，交互菜单复用模式明确报错；普通 SSH 和资产直连保留原行为。移动端仅保留可选配置字段，未实现此桌面连接池。

Windows 限制依据 [Win32-OpenSSH Project Scope](https://github.com/PowerShell/Win32-OpenSSH/wiki/Project-Scope)。新菜单模式暂不接受外部私钥的配套 SSH 证书，避免复制私钥后改变其证书身份。

本次在 Apple Silicon macOS 进行了类型/原生检查和临时回环 SSH 服务测试；未运行 Windows/Linux 实机或真实 JumpServer 密码、OTP、资产菜单与部署策略测试。回环服务只使用测试生成的密钥、信任文件和本地端口，不读取用户私钥或连接业务主机。

## 全桌面鼠标高亮

| 平台 | 支持情况 |
| --- | --- |
| macOS | 系统设置中可开启，跨应用显示原生圆形高亮，可调整颜色、透明度和大小。 |
| Windows、Linux | 暂不支持，设置中明确提示并禁用操作。 |
| iOS、Android | 不包含此桌面功能。 |

默认关闭，默认颜色为 `#facc15`、透明度为 `0.7`、直径为 `32 pt`，大小可调 `16–96 pt`。所有调整立即应用并自动保存，无需保存按钮；连续调整串行处理并合并待处理的中间值，关闭设置页后仍完成最后一次调整。设置保存在当前空间的加密偏好中，工作区加载后应用。旧设置缺少大小字段时保持 `32 pt`，不重写旧数据。

运行时使用一个不激活、点击穿透的原生面板，保留系统指针。`NSEvent` 全局鼠标监听负责其他应用；主运行循环的 common-mode observer 在 `BeforeSources` 与 `AfterWaiting` 阶段读取鼠标位置，覆盖标准 AppKit 菜单和拖窗事件循环，仅位置变化时移动面板。observer 不创建输入源、定时器或线程，也不主动唤醒运行循环，空闲时不增加唤醒。关闭功能或退出进程后移除监听、observer 和面板。

不使用 `CGEventTap`，不检查或申请输入监控、辅助功能、录屏权限；不监听键盘，不保存鼠标轨迹。原生监听安装失败时明确报错，不自动申请更多权限或改变功能范围。

当前 macOS 安装包要求 macOS 13 及以上，使用跨应用全屏与 Stage Manager 窗口标志。依据见 [Apple Run Loops](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/Multithreading/RunLoopManagement/RunLoopManagement.html) 和 [Apple Event Monitoring](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/EventOverview/MonitoringEvents/MonitoringEvents.html)。

构建和非可视化测试不能代替真实桌面的鼠标跟随、多显示器与全屏交互验收。
