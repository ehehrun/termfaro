import SwiftUI

struct TransferImportView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.scenePhase) private var scenePhase
    let close: () -> Void
    @StateObject private var receiver = TransferReceiver()
    @State private var cameraError: String?
    @State private var compared = false
    @State private var localCredentials = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    if receiver.state == .scanning {
                        scanner
                    } else {
                        statusCard
                        if let code = receiver.code, receiver.state != .finished {
                            MobileCard {
                                Text("核对两端校验码").font(.headline)
                                Text(code).font(.system(size: 32, weight: .semibold, design: .monospaced))
                                    .tracking(5).textSelection(.enabled)
                                    .frame(maxWidth: .infinity).padding(.vertical, 6)
                                Text("确认与电脑上的六位数字一致，再允许电脑发送。")
                                    .font(.caption).foregroundStyle(.secondary)
                                Toggle("校验码一致", isOn: $compared)
                                    .font(.subheadline).disabled(receiver.state == .importing)
                            }
                        }
                        if let preview = receiver.preview { previewRows(preview) }
                        if let message = receiver.message {
                            MobileCard {
                                Label(receiver.state == .finished ? "导入结果" : "详细信息",
                                      systemImage: receiver.state == .finished ? "checkmark.circle" : "info.circle")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(receiver.state == .finished ? Color.green : Color.orange)
                                Text(message).font(.subheadline).foregroundStyle(.secondary)
                                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        if receiver.state == .failed { recoveryActions }
                    }
                }.padding(16).frame(maxWidth: 620).frame(maxWidth: .infinity)
            }
            .background(MobileStyle.canvas)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if receiver.state == .preview, let preview = receiver.preview {
                    VStack(spacing: 0) {
                        Divider()
                        Button {
                            receiver.confirm(model: model, compared: compared, allowLocalCredentials: localCredentials)
                        } label: {
                            Label("确认导入到本机", systemImage: "square.and.arrow.down")
                                .font(.body.weight(.semibold)).frame(maxWidth: .infinity, minHeight: 32)
                        }
                        .buttonStyle(.borderedProminent).controlSize(.large)
                        .disabled(!compared || (!preview.localCredentialHosts.isEmpty && !localCredentials))
                        .padding(16)
                    }.background(MobileStyle.panel)
                }
            }
            .navigationTitle(receiver.state == .finished ? "导入结果" : "扫码导入")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(receiver.state == .finished ? "完成" : "取消") { receiver.cancel(); close() }
                        .disabled(receiver.state == .importing)
                }
            }
        }
        .onAppear { UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil) }
        .onDisappear { receiver.cancel() }
        .onChange(of: scenePhase) { phase in
            if phase == .background { receiver.leaveForeground() }
        }
    }

    private var scanner: some View {
        VStack(spacing: 16) {
            HStack(spacing: 12) {
                MobileIcon(systemName: "qrcode.viewfinder")
                VStack(alignment: .leading, spacing: 4) {
                    Text("扫描电脑二维码").font(.headline)
                    Text("一次配对，加密传输所选主机与凭据。")
                        .font(.subheadline).foregroundStyle(.secondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
            if let cameraError {
                MobileCard {
                    Label("无法使用相机", systemImage: "camera.fill").font(.headline)
                    Text(cameraError).font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled)
                    Link("打开系统设置", destination: URL(string: UIApplication.openSettingsURLString)!)
                        .frame(minHeight: 44)
                }
            } else {
                QRScanner(scanned: { receiver.scan($0, model: model) }, failed: { cameraError = $0 })
                    .aspectRatio(1, contentMode: .fit).frame(maxWidth: 420)
                    .clipShape(RoundedRectangle(cornerRadius: 20))
                    .overlay(alignment: .bottom) {
                        Label("将电脑二维码放入镜头", systemImage: "qrcode")
                            .font(.caption.weight(.medium)).foregroundStyle(.white)
                            .padding(.horizontal, 14).padding(.vertical, 9)
                            .background(.black.opacity(0.65), in: Capsule()).padding(16)
                            .allowsHitTesting(false)
                    }
            }
            MobileCard {
                Label("附近直连", systemImage: "wifi").font(.subheadline.weight(.semibold))
                Text("两端开启 Wi-Fi 并允许本地网络访问，无需连接同一 Wi-Fi；电脑选择局域网方式时，仍需同一网络。")
                    .font(.caption).foregroundStyle(.secondary)
                Label("二维码不含密码、私钥或共享密钥", systemImage: "lock.shield")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private var statusCard: some View {
        MobileCard {
            HStack(spacing: 12) {
                if receiver.state == .connecting || receiver.state == .waiting || receiver.state == .importing {
                    LighthouseLoader(label: "正在处理传输").frame(width: 36, height: 36)
                } else {
                    MobileIcon(systemName: receiver.state == .failed ? "exclamationmark.triangle" : "checkmark.shield",
                               color: receiver.state == .failed ? .orange : .green)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(statusTitle).font(.headline)
                    if !receiver.address.isEmpty {
                        Text(receiver.address).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                    }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var statusTitle: String {
        switch receiver.state {
        case .scanning: return "扫描电脑二维码"
        case .connecting: return "正在连接电脑…"
        case .waiting: return "等待电脑允许发送"
        case .preview: return "确认导入内容"
        case .importing: return "正在安全保存…"
        case .finished: return "传输已结束"
        case .failed: return "本次导入未完成"
        }
    }

    private var recoveryActions: some View {
        MobileCard {
            if receiver.canRetry {
                Button {
                    compared = false; localCredentials = false
                    receiver.retry(model: model)
                } label: {
                    Label("重试连接", systemImage: "arrow.clockwise")
                        .frame(maxWidth: .infinity, minHeight: 30)
                }.buttonStyle(.borderedProminent).controlSize(.large)
            }
            Button {
                compared = false; localCredentials = false; cameraError = nil
                receiver.rescan()
            } label: {
                Label("重新扫描二维码", systemImage: "qrcode.viewfinder")
                    .frame(maxWidth: .infinity, minHeight: 30)
            }.buttonStyle(.bordered).controlSize(.large)
            if receiver.canOpenSettings {
                Link("打开系统设置", destination: URL(string: UIApplication.openSettingsURLString)!)
                    .frame(maxWidth: .infinity, minHeight: 44)
            }
            Text("电脑二维码已过期时，请在电脑重新创建后扫描。")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    @ViewBuilder private func previewRows(_ preview: TransferImportPreview) -> some View {
        let incoming = Dictionary(uniqueKeysWithValues: preview.newCredentials.map { ($0.id, $0) })
        let existing = Dictionary(uniqueKeysWithValues: preview.credentials.credentials.map { ($0.id, $0) })
        MobileCard {
            Text("导入预览").font(.headline)
            HStack(spacing: 24) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("\(preview.newHosts.count)").font(.title2.weight(.semibold)).monospacedDigit()
                    Text("新增主机").font(.caption).foregroundStyle(.secondary)
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text("\(preview.newCredentials.count)").font(.title2.weight(.semibold)).monospacedDigit()
                    Text("新增凭据").font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
            }
            Text("跳过本机已有的 \(preview.skippedHostCount) 台主机、\(preview.skippedCredentialCount) 项凭据。")
                .font(.caption).foregroundStyle(.secondary)
        }
        if !preview.newHosts.isEmpty {
            MobileCard {
                Text("新增主机").font(.headline)
                ForEach(preview.newHosts) { host in
                    let bound = host.credentialId.flatMap { existing[$0] ?? incoming[$0] }
                    let account = if let bound, bound.kind == .password { bound.username } else { host.username }
                    VStack(alignment: .leading, spacing: 5) {
                        HStack(spacing: 10) {
                            MobileIcon(systemName: "server.rack")
                            VStack(alignment: .leading, spacing: 3) {
                                Text(host.name).font(.subheadline.weight(.semibold))
                                Text("\(host.hostname):\(host.port)").font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                            }
                        }
                        Text("登录账户：\(account)").font(.caption).textSelection(.enabled)
                        if let id = host.credentialId {
                            if let credential = incoming[id] {
                                Text("导入凭据：\(credentialLabel(credential))").font(.caption).foregroundStyle(.secondary)
                            } else if let local = existing[id] {
                                Text("引用本机已有凭据：\(credentialLabel(local))").font(.caption).foregroundStyle(.orange)
                                if let path = local.identityFile, !path.isEmpty { Text("本机私钥文件引用：\(path)").font(.caption).foregroundStyle(.orange).textSelection(.enabled) }
                            } else { Text("凭据未传输且本机缺失：\(id)，连接前需补充。").font(.caption).foregroundStyle(.orange) }
                        } else { Text("未绑定凭据，连接时认证。").font(.caption).foregroundStyle(.secondary) }
                        if !host.identityFile.isEmpty {
                            Text("原设备私钥路径仅为引用，不会搬运或读取：\(host.identityFile)").font(.caption).foregroundStyle(.orange).textSelection(.enabled)
                        }
                        if !host.proxyJump.isEmpty { Text("保留 ProxyJump：\(host.proxyJump)，iOS 当前不支持此连接方式。").font(.caption).foregroundStyle(.secondary) }
                        if let jump = host.jumpserver { Text("JumpServer 资产：\(jump.asset) · 资产账户：\(jump.username)").font(.caption).textSelection(.enabled) }
                    }.padding(.vertical, 4)
                    if host.id != preview.newHosts.last?.id { Divider() }
                }
            }
        }
        if !preview.newCredentials.isEmpty {
            MobileCard {
                Text("新增凭据").font(.headline)
                ForEach(preview.newCredentials) { credential in
                    HStack(spacing: 10) {
                        MobileIcon(systemName: credential.kind == .password ? "lock" : "key")
                        VStack(alignment: .leading, spacing: 3) {
                            Text(credential.name).font(.subheadline.weight(.medium))
                            Text(credential.kind == .password ? "登录密码 · \(credential.username)" : "已保存私钥")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
                Text("密码和私钥不会在此显示；它们使用本机既有设备密钥重新加密。服务器信任记录不会导入。")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        if !preview.localCredentialHosts.isEmpty {
            MobileCard {
                Label("需要确认本机凭据关联", systemImage: "key.fill").font(.headline).foregroundStyle(.orange)
                Text("这些新增主机将使用手机已有的同 ID 凭据：\(preview.localCredentialHosts.map(\.name).joined(separator: "、"))")
                    .font(.subheadline)
                Toggle("我确认使用上述本机已有凭据", isOn: $localCredentials)
                    .font(.subheadline).disabled(receiver.state == .importing)
            }
        }
    }

    private func credentialLabel(_ credential: Credential) -> String {
        credential.kind == .password ? "\(credential.name) · 登录密码 · \(credential.username)" : "\(credential.name) · SSH 私钥"
    }
}
