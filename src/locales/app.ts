export const appEnglish = {
  "请填写扫描任务名称。": "Enter a scan task name.",
  "请选择需要扫描的主机。": "Select hosts to scan.",
  "请至少启用一项检查。": "Enable at least one check.",
  "阈值须在 0–100 之间，严重阈值应比预警阈值更严格。":
    "Thresholds must be between 0 and 100; the critical threshold must be stricter than the warning threshold.",
  正常: "Normal",
  预警: "Warning",
  异常: "Critical",
  未完成: "Incomplete",
  不支持: "Unsupported",
  待扫描: "Queued",
  等待验证: "Awaiting authentication",
  扫描中: "Scanning",
  内存: "Memory",
  磁盘: "Disk",
  健康扫描: "Health Scan",
  加入扫描任务: "Add to scan task",
  "请选择 SSH 主机。": "Select SSH hosts.",
  个扫描任务: "scan tasks",
  目标任务: "Target task",
  "OpenSSH config 纯文本格式": "OpenSSH config plain-text format",
  "选择 OpenSSH 的 config 纯文本文件，读取其中的主机连接信息。":
    "Choose an OpenSSH config plain-text file to import its host connection settings.",
  "每个 Host 块代表一台主机。IdentityFile 是私钥文件路径，不是私钥内容。":
    "Each Host block defines a host. IdentityFile is the private-key file path, not the key contents.",
  "常见位置：macOS / Linux 为 ~/.ssh/config；Windows 为 %USERPROFILE%\\.ssh\\config。":
    "Typical locations: ~/.ssh/config on macOS / Linux; %USERPROFILE%\\.ssh\\config on Windows.",
  选择配置文件: "Choose config file",
  基础指标: "Basic metrics",
  检查项: "Check",
  "预警阈值（%）": "Warning (%)",
  "严重阈值（%）": "Critical (%)",
  "CPU、内存按已用比例判断，磁盘按可用比例判断。":
    "CPU and memory use the used percentage; disks use the available percentage.",
  关注的挂载点: "Mount points to check",
  "每行一个；留空检查全部实际挂载点。":
    "One per line; leave empty to check all actual mount points.",
  必须运行的容器: "Containers that must be running",
  每行一个容器名称: "One container name per line",
  忽略的容器: "Ignored containers",
  重启次数预警: "Restart-count warning",
  "观察窗口（秒）": "Observation window (seconds)",
  "首次扫描或观察间隔不足时，重启频率显示为观察不足。":
    "Restart frequency is marked as insufficient observation when there is no usable baseline.",
  运行方式: "Run mode",
  系统服务: "System service",
  "Docker 容器": "Docker container",
  服务名称: "Service name",
  容器名称: "Container name",
  "HTTP 健康检查地址": "HTTP health-check URL",
  "期望 HTTP 状态码": "Expected HTTP status",
  "TCP 监听端口": "TCP listening ports",
  添加端口: "Add port",
  移除端口: "Remove port",
  编辑扫描任务: "Edit scan task",
  新建扫描任务: "New scan task",
  任务名称: "Task name",
  扫描主机: "Scan hosts",
  按分组选择: "Select by group",
  添加: "Add",
  "JumpServer 暂不支持": "JumpServer is not supported yet",
  检查设置: "Check settings",
  任务默认设置: "Task defaults",
  单独设置: "Customize for host",
  跟随任务设置: "Use task defaults",
  "此主机跟随任务默认检查设置。": "This host uses the task default checks.",
  保存任务: "Save task",
  "读取扫描历史失败：{error}": "Could not read scan history: {error}",
  "健康扫描正在等待身份验证，请返回健康扫描继续。":
    "Health Scan is awaiting authentication. Return to Health Scan to continue.",
  "扫描任务已被删除，请重新创建。":
    "This scan task was deleted. Create a new task.",
  "扫描任务已存在，请重新创建。":
    "This scan task already exists. Create a new task.",
  扫描任务: "Scan task",
  选择扫描任务: "Select scan task",
  新建任务: "New task",
  删除扫描任务: "Delete scan task",
  立即扫描: "Scan now",
  取消扫描: "Cancel scan",
  扫描历史: "Scan history",
  仅看异常和未完成: "Problems and incomplete only",
  "新建任务并选择主机，开始健康扫描。":
    "Create a task and select hosts to start a health scan.",
  "选择任务并立即扫描，或查看历史结果。":
    "Select a task to scan now, or view previous results.",
  磁盘可用: "Disk available",
  服务检查: "Service checks",
  结论: "Result",
  "{count} / {total} 项需关注": "{count} / {total} need attention",
  "没有匹配的扫描结果。": "No matching scan results.",
  扫描详情: "Scan details",
  扫描时间: "Scan time",
  "删除扫描任务？": "Delete scan task?",
  "扫描历史仍会保留。": "Scan history will be kept.",
  批量删除: "Delete selected",
  "已选择 {count} 个连接": "{count} connections selected",
  "删除 {count} 个连接？": "Delete {count} connections?",
  "将删除所选连接及其关联的端口转发配置，已打开的会话和凭据会保留。":
    "The selected connections and their associated port forwarding settings will be deleted. Open sessions and credentials will be kept.",
  "已删除 {count} 个连接": "Deleted {count} connections",
  "已将 {count} 个连接移入「{group}」":
    "Moved {count} connections to “{group}”",
  "所选连接已变化，请重新选择。":
    "The selected connections have changed. Select them again.",
  "目标分组已不存在，请重新选择。":
    "The destination group no longer exists. Choose another group.",
  移动到分组: "Move to group",
  选择连接: "Select connections",
  主机选择区域: "Host selection area",
  "至少 {duration}": "At least {duration}",
  未记录登录成功时间: "Successful login time not recorded",
  未记录凭据名称: "Credential name not recorded",
  日志: "Logs",
  连接记录: "Connection history",
  "搜索主机、地址或凭据": "Search hosts, addresses or credentials",
  连接时间: "Connection time",
  凭据名称: "Credential name",
  活跃时长: "Active duration",
  状态: "Status",
  连接中: "Connecting",
  已连接: "Connected",
  已断开: "Disconnected",
  连接失败: "Connection failed",
  记录中断: "Recording interrupted",
  连接详情: "Connection details",
  连接成功后的信息: "Information after successful login",
  尚无连接记录: "No connection history yet",
  "没有匹配的连接记录。": "No matching connection records.",
  "正在读取连接记录…": "Reading connection history…",
  "读取连接记录失败：{error}": "Could not read connection history: {error}",
  "连接日志监听失败：{error}":
    "Could not listen for connection log updates: {error}",
  "请在 Termfaro 桌面应用中查看连接日志。":
    "View connection logs in the Termfaro desktop app.",
  未绑定凭据: "No credential bound",
  尚未连接成功: "Not connected successfully yet",
  暂无登录信息: "No login information available",
  登录成功时间: "Successful login time",
  结束时间: "End time",
  结束时间未知: "End time unknown",
  尚未结束: "Not ended yet",
  退出码: "Exit code",
  "仅保留最近 1000 条连接记录":
    "Only the latest 1,000 connection records are retained",
  "查看 {name} 的连接记录": "View connection history for {name}",
  所选主机暂无记录: "No records for the selected host",
  "连接主机后，记录会显示在这里。":
    "Records appear here after you connect to a host.",
  "记录中断，结束时间未知。":
    "Recording was interrupted; the end time is unknown.",
  加载更多: "Load more",
  导入: "Import",
  备份口令: "Backup passphrase",
  解密并预览: "Decrypt and preview",
  "输入所选文件的备份口令，解密后预览并确认导入。":
    "Enter the selected file's backup passphrase, then review the decrypted data and confirm the import.",
  "当前窗口状态已变化，请重新打开备份。":
    "The window state changed. Open the backup again.",
  查看配置详情: "View configuration details",
  "新记录将追加到当前工作区；已有配置保留，仅按你的选择处理冲突。":
    "New records will be added to this workspace. Existing settings are kept; conflicts are resolved only as you choose.",
  "请逐项选择保留已有配置或使用导入配置。":
    "For each conflict, choose to keep the existing settings or use the imported settings.",
  保留已有配置: "Keep existing settings",
  使用导入配置: "Use imported settings",
  确认合并并导入: "Merge and import",
  "工作区已变化，请重新检查冲突。":
    "The workspace has changed. Review the conflicts again.",
  "导入记录的 ID 与其他类型的已有配置冲突，请先修改源配置。":
    "An imported record has the same ID as an existing record of another type. Correct the source first.",
  "导入主机匹配多条已有配置，请先处理重复主机后重新导入。":
    "An imported host matches multiple existing records. Resolve the duplicate hosts before importing again.",
  "多条导入记录匹配同一已有配置，请先处理重复记录后重新导入。":
    "Multiple imported records match the same existing record. Resolve the duplicates before importing again.",
  "主机、分组、本地终端、串口连接、命令片段和转发配置会加密为 .tto 文件。请妥善保管口令。":
    "Hosts, groups, local terminals, serial connections, snippets and forwarding settings are encrypted into a .tto file. Keep the password safe.",
  "没有可读取的本地终端会话。": "No local terminal session is available.",
  "正在读取终端当前目录…": "Reading the terminal's current directory…",
  "无法自动读取当前目录，请手动填写或选择文件夹：{error}":
    "Could not read the current directory. Enter it or choose a folder: {error}",
  "导出连接、分组、命令片段和转发配置，用口令加密为 .tto 文件。":
    "Export connections, groups, snippets and forwarding rules in a passphrase-encrypted .tto file.",
  分组内还没有连接: "No connections in this group",
  "新建主机或本地终端，会自动加入当前分组。":
    "New hosts and local terminals are added to this group automatically.",
  "分组「{name}」已存在。": "Group “{name}” already exists.",
  "这个分组已被删除，请重新创建。": "This group was deleted. Create it again.",
  "这个本地终端已被删除，请重新创建。":
    "This local terminal was deleted. Create it again.",
  "本地终端配置已存在，请重新打开编辑。":
    "This local terminal already exists. Open it again to edit.",
  "请在 Termfaro 桌面应用中打开本地终端。":
    "Open local terminals in the Termfaro desktop app.",
  "编辑分组 {name}": "Edit group {name}",
  个连接: " connections",
  个本地终端: " local terminals",
  "这将替换当前工作空间中的 {hosts} 台主机、{snippets} 个命令片段、{tunnels} 个转发配置、{groups} 个分组与 {locals} 个本地终端。需要保留旧配置时，请先取消并导出备份。":
    "This replaces {hosts} hosts, {snippets} snippets, {tunnels} forwarding rules, {groups} groups and {locals} local terminals in the current workspace. Cancel and export a backup first if you need to keep them.",
  终端会话: "Terminal sessions",
  端口转发: "Port forwarding",
  关于与隐私: "About & privacy",
  "窗口背景更新失败：": "Could not update the window background: ",
  "窗口外观更新失败：": "Could not update the window appearance: ",
  "当前为浏览器界面预览，请在 Termfaro 桌面应用中保存数据。":
    "This is a browser preview. Save data in the Termfaro desktop app.",
  "请先解锁本地工作区，再保存或导入配置。":
    "Unlock the local workspace before saving or importing settings.",
  "请先在系统设置中选择存储方式，再保存数据。":
    "Choose a storage protection method in System Settings before saving data.",
  "正在保存上一项修改，请稍后再试。":
    "The previous change is still being saved. Try again shortly.",
  "正在保存本地数据，请稍后再试。":
    "Local data is being saved. Try again shortly.",
  凭据已保存: "Credential saved",
  存储与安全设置已更新: "Storage and security settings updated",
  "SSH、SCP 与本地终端需要 Termfaro 桌面应用。当前仅为界面预览。":
    "SSH, SCP and local terminals require the Termfaro desktop app. This is a preview.",
  "这个会话已关闭。": "This session has closed.",
  "传输任务和端口转发不能直接复制。":
    "Transfers and port forwarding cannot be duplicated.",
  "请先解锁本地工作区，再导入配置。":
    "Unlock the local workspace before importing settings.",
  "没有找到可导入的具体 Host 条目。":
    "No concrete Host entries were found to import.",
  "OpenSSH 配置": "OpenSSH configuration",
  "关闭标签快捷键注册失败：": "Could not register the close-tab shortcut: ",
  "系统设置快捷键注册失败：":
    "Could not register the System Settings shortcut: ",
  工作区标签: "Workspace tabs",
  工作空间菜单: "Workspace menu",
  本地工作空间: "Local workspace",
  "请输入不含控制字符的会话名称。":
    "Enter a session name without control characters.",
  "关闭 新连接": "Close new connection",
  新建连接标签: "New connection tab",
  新建连接: "New connection",
  主导航: "Main navigation",
  主机分组: "Host groups",
  添加带分组的主机: "Add a host to a group",
  收藏: "Favorites",
  解锁后显示分组: "Unlock to show groups",
  暂无分组: "No groups yet",
  系统设置: "System Settings",
  本地工作区已锁定: "Local workspace locked",
  "按需解锁 · 启动不访问凭据库":
    "Unlock on demand · No credential access at startup",
  "浏览器界面预览 · SSH、加密存储与文件操作在桌面应用中运行。":
    "Browser preview · SSH, encrypted storage and file operations run in the desktop app.",
  本地工作区仍未解锁: "The local workspace is still locked",
  无法检查本地工作区: "Could not check the local workspace",
  "原有数据未被修改，临时连接与本地终端仍可使用。":
    "Existing data is unchanged. Temporary connections and local terminals remain available.",
  重新解锁: "Try unlocking again",
  重新检查: "Check again",
  "正在检查本地工作区…": "Checking the local workspace…",
  "输入 user@host:port 建立临时连接，无需解锁":
    "Enter user@host:port for a temporary connection without unlocking",
  "搜索主机，或输入 user@host:port 快速连接":
    "Search hosts, or enter user@host:port to connect",
  搜索或快速连接: "Search or quick connect",
  "导入 / 导出": "Import / Export",
  "导入 OpenSSH 配置": "Import OpenSSH configuration",
  导入加密备份: "Import encrypted backup",
  导出: "Export",
  导出加密备份: "Export encrypted backup",
  终端: "Terminal",
  全部主机: "All hosts",
  清除筛选: "Clear filters",
  卡片视图: "Card view",
  列表视图: "List view",
  收藏的主机: "Favorite hosts",
  尚未添加主机: "No hosts yet",
  "添加 SSH 连接，或导入已有的 OpenSSH 配置。":
    "Add an SSH connection or import an existing OpenSSH configuration.",
  导入配置: "Import configuration",
  没有找到匹配的主机: "No matching hosts",
  "试试其他名称、地址或标签。": "Try another name, address or tag.",
  主机地址已复制: "Host address copied",
  台主机: "hosts",
  个分组: "groups",
  本地加密存储: "Encrypted local storage",
  凭据已删除: "Credential deleted",
  "请先打开一个终端会话。": "Open a terminal session first.",
  "命令包含控制字符，请手动在终端中输入。":
    "The command contains control characters. Enter it manually in the terminal.",
  "命令已填入终端，请检查后按回车执行。":
    "Command inserted. Review it and press Enter to run.",
  "请先解锁本地工作区，再应用远程快照。":
    "Unlock the local workspace before applying a remote snapshot.",
  "下一段连接，从这里开始。": "Start your next connection here.",
  "从主机列表连接远程服务器，或打开一个本地终端。":
    "Connect to a server from your hosts or open a local terminal.",
  "引用的凭据已被删除，请重新选择认证方式。":
    "The referenced credential was deleted. Choose another authentication method.",
  "这台主机已被移除，请关闭编辑面板后重新选择。":
    "This host was removed. Close the editor and select another host.",
  主机已更新: "Host updated",
  主机已添加: "Host added",
  关闭会话组: "Close session group",
  关闭会话: "Close session",
  "请先解锁本地工作区，再导入或导出配置。":
    "Unlock the local workspace before importing or exporting settings.",
  本地加密备份: "Encrypted local backup",
  确认导入工作空间: "Confirm workspace import",
  "来源：": "Source: ",
  个命令片段: "snippets",
  个转发配置: "port forwarding rules",
  "SSH 主机将追加到当前工作空间，已有配置保留。":
    "SSH hosts will be added to this workspace. Existing settings will be kept.",
  部分配置需要手动处理: "Some settings need manual attention",
  "导入不包含私钥文件，也不会自动连接任何主机。请检查本机私钥路径。 本地数据按系统设置中选择的方式加密保存。":
    "Imports do not include private-key files or connect to any hosts. Check your local key paths. Local data is encrypted using the protection selected in System Settings.",
  工作空间已导入: "Workspace imported",
  确认替换并导入: "Replace and import",
  追加主机: "Add hosts",
  关闭通知: "Dismiss notification",
  取消收藏: "Remove from favorites",
  收藏主机: "Favorite host",
  复制地址: "Copy address",
  移除主机: "Remove host",
  移除: "Remove",
  "选择 .tto 或旧版 .termato 文件并输入导出时的口令，解密后先预览再导入。":
    "Choose a .tto or legacy .termato file and enter its export passphrase. Review the decrypted contents before importing.",
  再次输入口令: "Confirm passphrase",
  "口令需为 12–1024 个 UTF-8 字节。":
    "The passphrase must contain 12–1024 UTF-8 bytes.",
  "两次输入的口令不一致。": "The passphrases do not match.",
  "备份包含私钥路径引用，不包含私钥文件、登录密码或 Vault 令牌。":
    "Backups include private-key paths, not private-key files, login passwords or Vault tokens.",
  "处理中…": "Processing…",
  加密并选择保存位置: "Encrypt and choose location",
  选择文件并解密: "Choose file and decrypt",
  本地工作区状态尚未确认: "Local workspace status is unknown",
  "输入主密码即可解锁配置与凭据，此方式不访问系统凭据库。":
    "Enter your master password to unlock settings and credentials. This does not access the system credential store.",
  "已保存的主机与配置保持加密。点击解锁时才会按需访问系统凭据库。":
    "Saved hosts and settings remain encrypted. The system credential store is accessed only when you unlock.",
  "请先重新检查本地数据。状态确认前不会改写工作区，临时连接仍可使用。":
    "Check local data again. The workspace will not be changed until its status is confirmed. Temporary connections remain available.",
  重新检查工作区: "Check workspace again",
  临时连接: "Temporary connection",
  "Termfaro 图标": "Termfaro icon",
  "SSH / SCP 桌面客户端": "SSH / SCP desktop client",
  本地预览版: "Local preview",
  数据与隐私: "Data & privacy",
  连接配置: "Connection settings",
  "本机加密保存，可选择主密码或系统凭据库保管密钥，本次会话复用已解锁密钥。":
    "Encrypted locally, with the key protected by a master password or the system credential store. The unlocked key is reused for this app session.",
  私钥: "Private keys",
  "引用本地文件或在本机加密保存；不进入导出或 Vault。":
    "Reference local files or save encrypted copies locally. Private keys are excluded from exports and Vault.",
  保存目录: "Data directory",
  "可在「系统设置 → 存储与安全」中选择保护方式和保存目录。":
    "Choose the protection method and data directory in System Settings → Storage & security.",
  同步: "Sync",
  "仅在手动上传或下载时连接指定的 OpenBao。":
    "Connects to your OpenBao server only when you upload or download manually.",
  应用服务: "App services",
  "无账户、遥测、广告或自动更新请求。":
    "No accounts, telemetry, ads or automatic update requests.",
  运行环境: "Runtime",
  连接与传输: "Connections & transfers",
  "内置 SSH／SFTP 客户端，无需另行安装 OpenSSH。":
    "SSH/SFTP clients are bundled. No separate OpenSSH installation is needed.",
  "本地 PTY、SSH、交互式 SFTP 与端口转发。":
    "Local PTY, SSH, interactive SFTP and port forwarding.",
  "远程 Vault": "Remote Vault",
  验证状态: "Validation status",
  "macOS 本地构建通过；Windows/Linux 待实机验证。尚未经过独立安全审计。":
    "The macOS build has passed local checks. Windows/Linux need native validation. No independent security audit has been performed.",
  导出备份: "Export backup",
  "主密码需为 12–1024 个 UTF-8 字节。":
    "The master password must contain 12–1024 UTF-8 bytes.",
  "两次输入的主密码不一致。": "The master passwords do not match.",
  "设置本地数据目录与密钥保管方式。":
    "Choose the local data directory and how its encryption key is protected.",
  存储与安全: "Storage & security",
  "配置与凭据始终加密保存在数据目录。两种方式只决定解密密钥如何保管。":
    "Settings and credentials are always encrypted in the data directory. These options determine how the decryption key is protected.",
  "请在 Termfaro 桌面应用中设置存储与安全。":
    "Configure storage and security in the Termfaro desktop app.",
  "正在读取存储设置…": "Reading storage settings…",
  会话锁: "Session lock",
  "正在读取会话锁设置…": "Reading session lock settings…",
  "当前 PIN": "Current PIN",
  "新 PIN": "New PIN",
  "确认 PIN": "Confirm PIN",
  "设置 PIN": "Set PIN",
  "更改 PIN": "Change PIN",
  "PIN 需为 4–6 位英文字母或数字，区分大小写。": "Use 4–6 ASCII letters or digits. Case matters.",
  "会话 PIN": "Session PIN",
  生物识别: "Biometrics",
  "请先设置 PIN。": "Set a PIN first.",
  "Touch ID 当前不可用。": "Touch ID is currently unavailable.",
  "请先在设置中选择可用的会话解锁方式。":
    "Choose an available session unlock method in Settings first.",
  "使用会话 PIN": "Use session PIN",
  "使用 Touch ID 解锁": "Unlock with Touch ID",
  "解锁此终端会话": "Unlock this terminal session",
  "启用会话 Touch ID 解锁": "Enable Touch ID for session unlock",
  "允许使用 Touch ID 解锁会话": "Allow Touch ID to unlock sessions",
  "使用当前系统账号录入的指纹，仅用于当前空间。": "Uses fingerprints enrolled for the current system account, for this profile only.",
  "两次输入的 PIN 不一致。": "The PINs do not match.",
  "会话锁 PIN 已保存。": "Session lock PIN saved.",
  锁定会话: "Lock session",
  会话已锁定: "Session locked",
  "输入会话 PIN": "Enter session PIN",
  解锁会话: "Unlock session",
  "请先在设置中配置会话 PIN。": "Set a session PIN in Settings first.",
  密钥保管方式: "Encryption key protection",
  系统凭据库: "System credential store",
  "由当前系统账户保管解密密钥，按需授权后解锁本地数据。":
    "Your current system account protects the decryption key. Authorize access when needed to unlock local data.",
  "完全不使用系统凭据库，每次启动由主密码解锁数据目录。":
    "Does not use the system credential store. Unlock the data directory with your master password after each launch.",
  "请选择一种方式后应用设置。":
    "Select a protection method, then apply settings.",
  新主密码: "New master password",
  输入主密码: "Enter master password",
  留空保留当前主密码: "Leave blank to keep the current master password",
  确认主密码: "Confirm master password",
  再次输入主密码: "Enter master password again",
  更换主密码时再次输入: "Enter again when changing the master password",
  "两栏留空保留当前主密码；填写后将更换主密码。":
    "Leave both fields blank to keep your master password, or fill them to change it.",
  "主密码不保存，请自行保管；遗失后无法解锁。":
    "Your master password is not saved. Keep it safe; losing it prevents access to your data.",
  数据保存目录: "Data directory",
  "选择目录中…": "Choosing directory…",
  选择目录: "Choose directory",
  恢复默认: "Restore default",
  默认目录: "Default directory",
  自定义目录: "Custom directory",
  "当前目录：": "Current directory: ",
  "变更目录时，现有加密数据会迁移并立即切换。目标目录已有 Termfaro 数据时会停止，不覆盖已有文件。":
    "Changing the directory moves existing encrypted data and switches to the new location. Migration stops if Termfaro data already exists there; no files are overwritten.",
  "连接使用的临时私钥仍留在本机，不进入所选目录。":
    "Temporary connection keys stay on this device, outside the selected directory.",
  应用设置前请解锁本地数据: "Unlock local data before applying settings",
  "当前数据仍由系统凭据库保护，转换前需解锁一次；转换完成后使用主密码，不再访问系统凭据库。":
    "Your data is currently protected by the system credential store. Unlock it once to convert; afterward, the master password is used without accessing the system credential store.",
  "先使用当前方式解锁，再切换目录、密钥保管方式或主密码。":
    "Unlock with the current method before changing the directory, key protection or master password.",
  "存储与安全设置已应用。": "Storage and security settings applied.",
  "应用中…": "Applying…",
  应用设置: "Apply settings",
  "OpenBao Vault": "OpenBao Vault",
  "外观设置已生效，但未能保存：{error}":
    "Appearance settings applied but could not be saved: {error}",
  "无法加载导入字体：{error}": "Could not load imported fonts: {error}",
  "关闭 {name}": "Close {name}",
  "关闭 {name} 会话组": "Close session group {name}",
  移回主窗口: "Move back to main window",
  "{count} 运行中": "{count} running",
  "{count} 台主机 · 加密存储": "{count} hosts · Encrypted storage",
  "已移除主机 {name}": "Removed host {name}",
  "加密备份已导出：{path}": "Encrypted backup exported: {path}",
  "这将替换当前工作空间中的 {hosts} 台主机、{snippets} 个命令片段和 {tunnels} 个转发配置。需要保留旧配置时，请先取消并导出备份。":
    "This replaces {hosts} hosts, {snippets} snippets and {tunnels} forwarding rules in the current workspace. Cancel and export a backup first if you need to keep the old settings.",
  "连接 {name}": "Connect to {name}",
  "{name} 更多操作": "More actions for {name}",
  "移除「{name}」及其转发配置？":
    "Remove “{name}” and its port forwarding settings?",
  用户空间: "Profiles",
  默认空间: "Default profile",
  当前空间: "Current profile",
  空间名称: "Profile name",
  空间密码: "Profile password",
  确认空间密码: "Confirm profile password",
  创建空间: "Create profile",
  切换空间: "Switch profile",
  选择用户空间: "Choose a profile",
  "切换到「{name}」": "Switch to “{name}”",
  "切换到「{name}」会重新启动 Termfaro，并关闭现有会话与后台任务。":
    "Switching to “{name}” restarts Termfaro and closes current sessions and background tasks.",
  "解锁「{name}」": "Unlock “{name}”",
  "至少 6 个字符": "At least 6 characters",
  "空间密码至少需要 6 个字符。":
    "The profile password must be at least 6 characters.",
  "密码太长，请缩短后重试。": "The password is too long. Shorten it and try again.",
  "请输入空间密码。": "Enter the profile password.",
  "空间密码不正确。": "The profile password is incorrect.",
  "两次输入的空间密码不一致。": "The profile passwords do not match.",
  空间收件箱: "Profile inbox",
  "正在读取空间收件箱…": "Loading profile inbox…",
  "没有待接收的内容。": "No items to receive.",
  "来自「{name}」": "From “{name}”",
  "{hosts} 台主机、{snippets} 个片段、{credentials} 项凭据":
    "{hosts} hosts, {snippets} snippets, {credentials} credentials",
  丢弃: "Discard",
  接收: "Receive",
  发送: "Send",
  发送到用户空间: "Send to profile",
  已发送到用户空间: "Sent to profile",
  目标空间: "Destination profile",
  包含关联的密码和私钥凭据:
    "Include linked password and private key credentials",
  "随主机发送关联分组、端口转发、绑定片段和完整关联配置。本地私钥文件路径会留在当前空间。":
    "Host groups, port forwards, linked snippets and complete related configurations are sent with the hosts. Local private key file paths stay in this profile.",
  "「{name}」使用独立目录、空间密码和加密文件凭据。":
    "“{name}” has its own directory and password. Its credentials are stored in an encrypted file.",
} as const;
