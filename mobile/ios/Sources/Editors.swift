import SwiftUI
import UniformTypeIdentifiers

struct HostEditor: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State var host: Host
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("名称") {
                        TextField("例如：生产服务器", text: $host.name).multilineTextAlignment(.trailing)
                    }
                    LabeledContent("地址") {
                        TextField("IP 或域名", text: $host.hostname)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .multilineTextAlignment(.trailing)
                    }
                    LabeledContent("端口") {
                        TextField("22", value: $host.port, format: .number)
                            .keyboardType(.numberPad).multilineTextAlignment(.trailing)
                    }
                } header: {
                    Label("连接信息", systemImage: "server.rack")
                }
                Section {
                    LabeledContent("用户名") {
                        TextField("例如：root", text: $host.username)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .multilineTextAlignment(.trailing)
                    }
                    Picker("凭据", selection: $host.credentialId) {
                        Text("连接时输入").tag(String?.none)
                        ForEach(model.credentials.credentials) { credential in Text(credential.name).tag(Optional(credential.id)) }
                    }
                    .onChange(of: host.credentialId) { id in
                        if let credential = model.credentials.credentials.first(where: { $0.id == id }), credential.kind == .password { host.username = credential.username }
                    }
                } header: {
                    Label("登录认证", systemImage: "key")
                } footer: {
                    Text("选择登录密码凭据时，会自动填入对应用户名。")
                        .font(.footnote)
                }
                Section("整理") {
                    LabeledContent("分组") {
                        TextField("未分组", text: $host.group).multilineTextAlignment(.trailing)
                    }
                    Toggle("收藏", isOn: $host.favorite)
                    VStack(alignment: .leading, spacing: 6) {
                        Text("备注").font(.subheadline).foregroundStyle(.secondary)
                        TextField("添加备注", text: $host.note, axis: .vertical).lineLimit(2...4)
                    }.padding(.vertical, 3)
                }
                if !host.identityFile.isEmpty || !host.proxyJump.isEmpty || host.jumpserver != nil || host.idleTimeoutMinutes != nil {
                    Section {
                        if !host.identityFile.isEmpty { LabeledContent("私钥路径", value: host.identityFile).font(.subheadline) }
                        if !host.proxyJump.isEmpty { LabeledContent("代理跳转", value: host.proxyJump).font(.subheadline) }
                        if let jump = host.jumpserver { LabeledContent("JumpServer", value: "\(jump.username)@\(jump.asset)") }
                        if let minutes = host.idleTimeoutMinutes {
                            LabeledContent("桌面空闲断开", value: minutes == 0 ? "不自动断开" : "\(minutes) 分钟")
                                .font(.subheadline)
                        }
                    } header: {
                        Label("原有连接设置", systemImage: "slider.horizontal.3")
                    } footer: {
                        Text("这些字段会完整保留。iOS 私钥请导入凭据库；不支持的连接方式会在连接前明确报错。")
                            .font(.footnote)
                        if host.idleTimeoutMinutes != nil {
                            Text("空闲断开设置仅在桌面 SSH 终端生效，手机保留此配置。")
                                .font(.footnote)
                        }
                    }
                }
                if let error { Section("无法保存") { Text(error).foregroundStyle(.red).textSelection(.enabled) } }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(MobileStyle.canvas)
            .tint(MobileStyle.accent)
            .navigationTitle("编辑主机").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("取消") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("保存") {
                    do { try model.save(host: host); dismiss() } catch { self.error = error.localizedDescription }
                }.fontWeight(.semibold) }
            }
        }
    }
}

struct CredentialEditor: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State var credential: Credential
    @State private var secret = ""
    @State private var picking = false
    @State private var error: String?
    private var existing: Bool { model.credentials.credentials.contains { $0.id == credential.id } }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if existing {
                        LabeledContent("类型", value: credential.kind == .password ? "登录密码" : "SSH 私钥")
                    } else {
                        Picker("类型", selection: $credential.kind) {
                            Text("登录密码").tag(Credential.Kind.password)
                            Text("SSH 私钥").tag(Credential.Kind.sshKey)
                        }.pickerStyle(.segmented).labelsHidden()
                    }
                    LabeledContent("名称") {
                        TextField("便于识别的名称", text: $credential.name).multilineTextAlignment(.trailing)
                    }
                    LabeledContent(credential.kind == .sshKey ? "用户名（可选）" : "用户名") {
                        TextField("例如：root", text: $credential.username)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .multilineTextAlignment(.trailing)
                    }
                } header: {
                    Label("凭据信息", systemImage: "key")
                } footer: {
                    if existing { Text("已保存凭据的类型无法更改。").font(.footnote) }
                }
                Section {
                    if credential.kind == .password {
                        LabeledContent("密码") {
                            SecureField(existing ? "留空保留现有密码" : "输入登录密码", text: $secret)
                                .textContentType(.password).privacySensitive()
                                .multilineTextAlignment(.trailing)
                        }
                    } else {
                        Button { picking = true } label: { Label("从文件导入私钥", systemImage: "doc.badge.plus") }
                        VStack(alignment: .leading, spacing: 8) {
                            Text("私钥内容").font(.subheadline).foregroundStyle(.secondary)
                            TextEditor(text: $secret).font(.system(.caption, design: .monospaced))
                                .frame(minHeight: 120, maxHeight: 180)
                                .textInputAutocapitalization(.never).autocorrectionDisabled().privacySensitive()
                                .scrollContentBackground(.hidden)
                                .padding(8)
                                .background(MobileStyle.canvas, in: RoundedRectangle(cornerRadius: 10))
                                .overlay { RoundedRectangle(cornerRadius: 10).strokeBorder(MobileStyle.border, lineWidth: 0.5) }
                        }.padding(.vertical, 3)
                    }
                } header: {
                    Label(credential.kind == .password ? "登录密码" : "SSH 私钥", systemImage: credential.kind == .password ? "lock" : "doc.text")
                } footer: {
                    if credential.kind == .sshKey {
                        Text(existing ? "留空保留已保存的私钥。私钥口令在连接时输入，不会保存。" : "粘贴或导入 OpenSSH / PEM 私钥。私钥口令在连接时输入，不会保存。")
                            .font(.footnote)
                    }
                }
                Section {
                    Label("凭据使用设备随机密钥在本机加密。OTP / 验证码不会保存。", systemImage: "checkmark.shield")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                if let error { Section("无法保存") { Text(error).foregroundStyle(.red).textSelection(.enabled) } }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(MobileStyle.canvas)
            .tint(MobileStyle.accent)
            .navigationTitle(existing ? "编辑凭据" : "新建凭据").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("取消") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("保存") { save() }.fontWeight(.semibold) }
            }
            .fileImporter(isPresented: $picking, allowedContentTypes: [.data, .text], allowsMultipleSelection: false) { result in
                do {
                    let urls = try result.get()
                    guard let url = urls.first else { throw StoreError.invalid("没有选择私钥文件。") }
                    let access = url.startAccessingSecurityScopedResource()
                    defer { if access { url.stopAccessingSecurityScopedResource() } }
                    let values = try url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
                    guard values.isRegularFile == true, let size = values.fileSize, size <= 65536 else {
                        throw StoreError.invalid("请选择不超过 64 KiB 的私钥文件。")
                    }
                    secret = try String(contentsOf: url, encoding: .utf8)
                } catch { self.error = error.localizedDescription }
            }
        }
    }

    private func save() {
        do {
            if credential.kind == .sshKey, !secret.isEmpty {
                credential.identityFile = ""
                credential.storedPrivateKey = true
            }
            try model.save(credential: credential, secret: secret)
            secret = ""
            dismiss()
        } catch { self.error = error.localizedDescription }
    }
}
