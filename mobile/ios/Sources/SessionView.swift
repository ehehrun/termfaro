import SwiftUI

struct SessionView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let host: Host
    @StateObject private var client = SSHClient()
    @State private var files = false
    @State private var visitedFiles = false
    @State private var started = false
    @State private var error: String?
    @State private var importing = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                HStack(spacing: 12) {
                    HStack(spacing: 6) {
                        Circle().fill(statusColor).frame(width: 7, height: 7)
                        Text(statusTitle).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 10).padding(.vertical, 7)
                    .background(MobileStyle.panel, in: Capsule())
                    Spacer()
                    HStack(spacing: 3) {
                        viewTab("终端", icon: "terminal", selected: !files) { files = false }
                        viewTab("文件", icon: "folder", selected: files) { files = true }
                    }
                    .padding(3)
                    .background(MobileStyle.border.opacity(0.4), in: RoundedRectangle(cornerRadius: 13))
                    .frame(maxWidth: 210)
                }.padding(.horizontal, 12).padding(.vertical, 8)
                Divider()
                ZStack {
                    TerminalSurface(client: client).opacity(files ? 0 : 1).allowsHitTesting(!files)
                    if files || visitedFiles {
                        RemoteFilesView(client: client).opacity(files ? 1 : 0).allowsHitTesting(files)
                    }
                }
                if !files {
                    Divider()
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            key("Esc", "\u{1b}"); key("Tab", "\t"); key("^C", "\u{03}")
                            key("←", "\u{1b}[D"); key("↓", "\u{1b}[B"); key("↑", "\u{1b}[A"); key("→", "\u{1b}[C")
                        }.padding(.horizontal, 12).padding(.vertical, 8)
                    }.frame(height: 60).background(MobileStyle.canvas)
                }
                if let diagnostic = error ?? client.error {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.red)
                        Text(diagnostic).textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .font(.caption).padding(12)
                    .background(Color.red.opacity(0.08))
                }
            }
            .background(MobileStyle.canvas)
            .navigationTitle(host.name).navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("关闭") { client.disconnect(); dismiss() } }
                ToolbarItem(placement: .primaryAction) { Button { importing = true } label: { Image(systemName: "qrcode.viewfinder").frame(width: 44, height: 44).contentShape(Rectangle()) }.accessibilityLabel("扫码导入") }
            }
            .task {
                guard !started else { return }
                started = true
                do { try model.connect(host, client: client) } catch { self.error = error.localizedDescription }
            }
            .onDisappear { client.disconnect() }
            .onChange(of: files) { if $0 { visitedFiles = true } }
            .sheet(item: Binding(get: { client.challenge }, set: { _ in })) { challenge in
                AuthenticationView(challenge: challenge, client: client).interactiveDismissDisabled()
            }
            .tint(MobileStyle.accent)
        }
        .overlay { if importing { TransferImportView(close: { importing = false }).environmentObject(model) } }
    }

    private func key(_ label: String, _ sequence: String) -> some View {
        Button { client.input(Data(sequence.utf8)) } label: {
            Text(label).font(.system(.callout, design: .monospaced))
                .frame(width: 44, height: 44)
                .background(MobileStyle.panel, in: RoundedRectangle(cornerRadius: 10))
                .contentShape(Rectangle())
        }
            .buttonStyle(.plain).foregroundStyle(MobileStyle.accent)
            .opacity(client.state == "connected" ? 1 : 0.45)
            .disabled(client.state != "connected")
    }

    private var statusTitle: String {
        switch client.state {
        case "idle": return "待连接"
        case "connecting": return "连接中"
        case "authenticating": return "认证中"
        case "connected": return "已连接"
        case "closed": return "已断开"
        case "failed": return "连接失败"
        default: return client.state
        }
    }

    private var statusColor: Color {
        switch client.state {
        case "connected": return .green
        case "connecting", "authenticating": return .orange
        case "failed": return .red
        default: return .secondary
        }
    }

    private func viewTab(_ title: String, icon: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon).font(.subheadline.weight(.medium))
                .frame(maxWidth: .infinity, minHeight: 44)
                .foregroundStyle(selected ? MobileStyle.accent : Color.secondary)
                .background(selected ? MobileStyle.panel : Color.clear, in: RoundedRectangle(cornerRadius: 10))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct AuthenticationView: View {
    let challenge: AuthenticationChallenge
    @ObservedObject var client: SSHClient
    @State private var responses: [Int: String] = [:]

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    HStack(alignment: .top, spacing: 12) {
                        MobileIcon(systemName: challenge.kind == .hostTrust ? "key.fill" : "lock.shield", color: MobileStyle.accent)
                        VStack(alignment: .leading, spacing: 5) {
                            Text(challenge.kind == .hostTrust ? "确认服务器身份" : "验证连接身份").font(.headline)
                            if !challenge.name.isEmpty { Text(challenge.name).font(.subheadline).foregroundStyle(.secondary) }
                            if !challenge.instruction.isEmpty { Text(challenge.instruction).font(.subheadline).textSelection(.enabled) }
                        }
                    }.padding(.vertical, 4)
                }.listRowBackground(MobileStyle.panel)
                if let fingerprint = challenge.fingerprint {
                    Section("服务器指纹") {
                        Text(fingerprint).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                        Text("请通过可信渠道核对服务器指纹。确认后才会发送认证信息。")
                            .font(.caption).foregroundStyle(.secondary)
                    }.listRowBackground(MobileStyle.panel)
                }
                ForEach(challenge.prompts) { prompt in
                    Section {
                        if prompt.echo { TextField("请输入", text: response(prompt.id)).textInputAutocapitalization(.never).autocorrectionDisabled().frame(minHeight: 44) }
                        else { SecureField("请输入", text: response(prompt.id)).privacySensitive().frame(minHeight: 44) }
                    } header: {
                        Text(prompt.text).textCase(nil).textSelection(.enabled)
                    }.listRowBackground(MobileStyle.panel)
                }
                if challenge.kind == .keyboardInteractive {
                    Section { Label("验证码只用于本次认证，不会保存。", systemImage: "lock").font(.caption).foregroundStyle(.secondary) }
                        .listRowBackground(Color.clear)
                }
            }
            .scrollContentBackground(.hidden).background(MobileStyle.canvas)
            .navigationTitle(challenge.kind == .hostTrust ? "核对主机密钥" : "SSH 认证")
            .navigationBarTitleDisplayMode(.inline)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    Divider()
                    HStack(spacing: 12) {
                        Button { responses.removeAll(); client.disconnect() } label: {
                            Text("取消连接").frame(maxWidth: .infinity, minHeight: 44)
                        }.buttonStyle(.bordered)
                        Button {
                            client.answer(challengeID: challenge.id, responses: challenge.prompts.map { responses[$0.id, default: ""] }, trust: challenge.kind == .hostTrust)
                            responses.removeAll()
                        } label: {
                            Text(challenge.kind == .hostTrust ? "信任并继续" : "继续").fontWeight(.semibold)
                                .frame(maxWidth: .infinity, minHeight: 44)
                        }.buttonStyle(.borderedProminent)
                    }.padding(16)
                }.background(MobileStyle.canvas)
            }
            .tint(MobileStyle.accent)
            .onDisappear { responses.removeAll() }
        }
    }

    private func response(_ id: Int) -> Binding<String> {
        Binding(get: { responses[id, default: ""] }, set: { responses[id] = $0 })
    }
}
