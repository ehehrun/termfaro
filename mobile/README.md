# 原生移动端

- `ios/`：Swift／SwiftUI，SwiftTerm 原生终端，libssh2 + OpenSSL。
- `android/`：Kotlin／Jetpack Compose，JSch；只有终端渲染使用应用内离线 xterm WebView，主机、凭据、认证、文件传输均由原生代码处理。
- 桌面端继续使用根目录的 React／Tauri。移动应用不启动桌面 OpenSSH 子进程。

当前实现主机与凭据管理、SSH PTY、密码／私钥口令／多轮交互认证、服务器密钥确认和 SFTP 上传下载。Host 与 Credential 保留原有业务字段，设备上的桌面私钥路径需要重新导入。ProxyJump 尚未实现，配置了它的连接会明确报错。桌面分屏、串口、本地 shell、隧道、Vault 与备份互通暂未移植；不提供这些功能的占位操作。

主机可选的 `idleTimeoutMinutes` 配置会原样保留，当前仅由桌面交互 SSH 会话执行。手机端不据此启动空闲断开计时；它不是 SSH 保活或网络无响应超时。

两端默认随机生成独立设备密钥，用 AES-GCM 加密业务文件。iOS 密钥位于受文件保护且排除备份的 `.security` 目录，Android 位于 `noBackupFilesDir` 的独立目录；默认不使用 Keychain／Keystore。已有密文缺失密钥、密钥损坏或认证失败时保留文件并报告错误。OTP 与私钥口令只用于当次认证。移动端加密文件格式与桌面备份格式目前不能直接互换。

品牌更名保持原应用安装 ID，升级继续访问已有沙盒。iOS 首次升级将旧 `Application Support/Termato` 目录原子移动为 `Termfaro`，设备密钥与密文字节保持不变；新旧目录冲突或目录为符号链接时停止并保留原数据。Android 数据目录由原 applicationId 保持不变。

## 一次性扫码导入

电脑与手机连接同一局域网。在桌面 Home 菜单、主机卡片的更多菜单或分组内的工具栏选择“扫码传到手机”。从主机卡片或分组发起时，会预选对应的主机。确认要发送的主机、凭据和电脑的局域网地址，再生成二维码。手机打开“扫码导入”，扫描后核对两端六位验证码，在电脑允许发送，最后在手机预览并确认导入。

二维码仅含短期会话和公钥，不含主机、密码、私钥或共享密钥。传输使用 P-256 ECDH、HKDF-SHA256 和 AES-256-GCM；验证码在电脑认证手机证明并发出新随机挑战后生成。会话最多 180 秒，完成、取消、过期、切换数据目录或关闭主窗口时结束。不会保存配对设备或自动同步。

主机配置与凭据是独立记录，发送主机不会自动发送密码或私钥。传输时可显式勾选所选主机的关联凭据；未选择的关联凭据需要明确确认排除。手机若先前只导入了主机，可再次传输原 ID 的缺失凭据，无需删除已有主机；已存在的凭据不会被覆盖。仅引用电脑路径的私钥必须先在电脑凭据库中保存密钥内容才能传输，OTP 和私钥口令仍在连接时输入。

手机按原 ID 跳过已有主机和凭据，只追加新的记录。预览会显示新增和跳过数量。新主机如果绑定手机上保留的本地凭据，手机会在预览中提示并要求确认。主机保留原分组名称，手机在主机列表显示该名称。新增的主机和凭据使用手机自己的设备密钥一起提交，完成后向电脑发送加密回执。

只有明确勾选的已保存密码、私钥会传输；文件引用型密钥需要先在电脑凭据库导入实际私钥。裸主机的 `identityFile` 保留原值并提示需要补导，手机不会打开源设备路径。设备密钥、OTP、私钥口令和服务器信任记录不传输。原备份与 Vault 格式、内容范围不变。协议与跨平台测试向量在 [transfer/PROTOCOL.md](transfer/PROTOCOL.md)。

## iOS 未签名构建

需要 macOS、完整 Xcode、XcodeGen 2.45+、Node.js 22.12+。首次构建会通过 SwiftPM 下载固定版本依赖。Xcode 必须安装 Metal Toolchain，SwiftTerm 的着色器会在构建时编译：

```sh
xcodebuild -downloadComponent MetalToolchain
npm run build:ios
```

目标为 iOS 16+、arm64，支持 iPhone 与 iPad。构建入口关闭代码签名，产物为 `mobile/.artifacts/Termfaro_<version>_ios_unsigned.ipa`，其中包含 `Payload/Termfaro.app`；它必须由你签名后才能安装。原始 `.app` 在 `mobile/ios/.build/app/Build/Products/Release-iphoneos/Termfaro.app`。也可从 `project.yml` 生成 Xcode 工程后，自行配置 Team 与签名。

SwiftTerm 1.19.0 的固定版本构建插件只生成版本信息；命令行入口在审核该插件源码后允许运行它，不修改全局 Xcode 信任设置。应用自身没有插件下载或动态代码下载。

## Android 安装包

需要 JDK 21、Android SDK Platform 36、Build Tools 35.0.0、Node.js 22.12+。设置标准环境变量 `JAVA_HOME`、`ANDROID_HOME`，或在本地 `mobile/android/local.properties` 配置 `sdk.dir`；不提交本机路径。

```sh
npm run build:android
```

Gradle Wrapper 固定为 8.13，Android 8.0+（API 26）。产物 `mobile/.artifacts/Termfaro_<version>_android.apk` 使用本机构建的 debug 签名，可由你手动安装测试；它不是商店发布包。正式发布需要你自己的长期签名密钥与明确的发布授权。

固定 JSch 版本的窗口尺寸请求通过 `TermfaroWindowChange.kt` 保持 RFC 4254 的 `want_reply=false`，避免每次调整窗口等待 30 秒。升级 SSH 库时需保留窗口尺寸的真实协议回归检查。

## 验证

构建与测试通过命令行执行，不自动启动模拟器、UTM、Parallels 或设备，也不做截图／浏览器验证。真机的键盘、触摸、方向切换和系统文件提供器行为由你安装后验收。

iOS 加密存储测试直接在 macOS 的临时目录验证真实文件与 CryptoKit：

```sh
mkdir -p mobile/ios/.build/tests
swiftc mobile/ios/Sources/Models.swift mobile/ios/Sources/EncryptedStore.swift mobile/ios/Tests/StorageTests.swift -o mobile/ios/.build/tests/storage-tests
mobile/ios/.build/tests/storage-tests
```

Android 的 JVM 测试使用真实临时文件与 AES-GCM：

```sh
cd mobile/android
./gradlew --no-daemon testDebugUnitTest
```

扫码传输保留 v1 局域网，并支持 Mac 与 iOS 的 v2 附近点对点方式：手机在 App 内扫码后发现一次性 Bonjour 服务，无需同一 Wi‑Fi。需要新版 iOS App、附近设备、Wi‑Fi 和本地网络权限。传输方式不会静默切换；Android 继续使用 v1 局域网。

通过 LiveContainer 等宿主运行时，系统按宿主身份检查 Bonjour 授权。宿主必须在自己的 `NSBonjourServices` 中声明 `_termfaro._tcp`，并允许本地网络访问；只在 Termfaro 的 IPA 中声明并不足够。`NoAuth (-65555)` 不等于用户拒绝权限，反复重试不能补齐宿主声明。需要支持该服务的宿主构建，或将 Termfaro 作为独立应用签名安装；不能换用其他服务名绕过检查。

测试覆盖 v1/v2 独立协议向量与跨协议拒绝、认证挑战、大小限制、真实回环 TCP 与提交回执、重复记录跳过、双文件恢复和相机灰度帧的旋转、裁剪、行跨度。iOS 的独立命令行测试如下。

```sh
swiftc -parse-as-library mobile/ios/Sources/Models.swift mobile/ios/Sources/EncryptedStore.swift mobile/ios/Sources/TransferProtocol.swift mobile/ios/Sources/TransferTCP.swift mobile/ios/Tests/TransferTests.swift -o mobile/ios/.build/tests/transfer-tests
mobile/ios/.build/tests/transfer-tests mobile/transfer/vector.json
```

显式 Bonjour 跨语言集成测试（仅测试向量、临时导入目录，不启动界面）如下；它不等于物理 iPhone/Mac 的异网无线实测：

```sh
TERMFARO_PEER_SWIFT_TEST="$PWD/mobile/ios/.build/tests/transfer-tests" cargo test --manifest-path src-tauri/Cargo.toml --lib mobile_transfer::tests::peer_bonjour_to_swift_scan_import_and_authenticated_receipt -- --ignored --nocapture --test-threads=1
```

Android 的两个 SSH 协议测试仅在显式设置 `TERMFARO_SSH_TEST_PORT` 与 `TERMFARO_SSH_TEST_DIRECTORY`、启动独立回环 fixture 后执行；没有这些参数时会明确跳过。它们复用 `ios/Tests/ssh-server.cjs` 测试服务，本轮交付前已实际执行通过，未使用用户服务器。

iOS SSH 引擎的命令行协议测试会在临时目录生成独立密钥，启动只监听回环地址的测试 SSH 服务，验证主机信任、加密私钥、多轮 OTP、终端字节流与 SFTP；不读取用户私钥、不连接真实服务器。测试结束会关闭服务并删除临时文件：

```sh
node mobile/ios/Tests/ssh-smoke.mjs
```

此测试需要 macOS 和系统 `ssh-keygen`，并临时下载固定 `ssh2@1.17.0` 作为协议测试服务；该 Node.js 依赖不进入移动应用。
