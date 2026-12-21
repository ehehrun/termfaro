import SwiftUI
import UIKit

struct ContentView: View {
    @EnvironmentObject private var model: AppModel
    @State private var section: Section? = .hosts
    @State private var editingHost: Host?
    @State private var editingCredential: Credential?
    @State private var connectedHost: Host?
    @State private var search = ""
    @State private var deletingHost: Host?
    @State private var deletingCredential: Credential?
    @State private var forgetting: KnownHost?
    @State private var showingAbout = false
    @State private var importing = false

    private enum Section: String, CaseIterable, Identifiable {
        case hosts = "主机", credentials = "凭据库", knownHosts = "已知主机"
        var id: String { rawValue }
        var icon: String {
            switch self { case .hosts: return "server.rack"; case .credentials: return "key"; case .knownHosts: return "checkmark.shield" }
        }
    }

    var body: some View {
        Group {
            if model.ready {
                if UIDevice.current.userInterfaceIdiom == .phone {
                    TabView(selection: $section) {
                        ForEach(Section.allCases) { item in
                            NavigationStack { library(item) }
                                .tabItem { Label(item.rawValue, systemImage: item.icon) }
                                .tag(Optional(item))
                        }
                    }
                } else {
                    NavigationSplitView {
                        List(Section.allCases, selection: $section) { item in
                            NavigationLink(value: item) { Label(item.rawValue, systemImage: item.icon) }
                        }
                        .navigationTitle("Termfaro")
                        .toolbar {
                            Button { showingAbout = true } label: {
                                Image(systemName: "info.circle").frame(width: 44, height: 44)
                            }.accessibilityLabel("关于")
                        }
                    } detail: {
                        NavigationStack {
                            if let section { library(section) }
                            else { empty("选择一个资料库", detail: "管理主机、凭据和服务器信任记录。", icon: "sidebar.left") }
                        }
                    }
                }
            } else {
                VStack(spacing: 16) {
                    MobileIcon(systemName: "lock.trianglebadge.exclamationmark", color: .orange)
                    Text("无法打开加密数据").font(.headline)
                    Text(model.error ?? "存储未初始化。")
                        .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    Button("重试") { model.open() }.buttonStyle(.borderedProminent)
                }
                .multilineTextAlignment(.center)
                .padding(28)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(MobileStyle.canvas)
            }
        }
        .sheet(item: $editingHost) { HostEditor(host: $0).environmentObject(model) }
        .sheet(item: $editingCredential) { CredentialEditor(credential: $0).environmentObject(model) }
        .sheet(isPresented: $showingAbout) { AboutView() }
        .fullScreenCover(item: $connectedHost) { SessionView(host: $0).environmentObject(model) }
        .overlay { if importing { TransferImportView(close: { importing = false }).environmentObject(model) } }
        .alert("错误", isPresented: Binding(get: { model.ready && model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("好") { model.error = nil }
        } message: { Text(model.error ?? "") }
        .confirmationDialog("删除主机？", isPresented: Binding(get: { deletingHost != nil }, set: { if !$0 { deletingHost = nil } }), titleVisibility: .visible) {
            Button("删除", role: .destructive) { if let host = deletingHost { perform { try model.delete(host: host) } }; deletingHost = nil }
        }
        .confirmationDialog("删除凭据？绑定的主机将保留原引用。", isPresented: Binding(get: { deletingCredential != nil }, set: { if !$0 { deletingCredential = nil } }), titleVisibility: .visible) {
            Button("删除", role: .destructive) { if let credential = deletingCredential { perform { try model.delete(credential: credential) } }; deletingCredential = nil }
        }
        .confirmationDialog("移除信任记录？请先核对服务器密钥变更。", isPresented: Binding(get: { forgetting != nil }, set: { if !$0 { forgetting = nil } }), titleVisibility: .visible) {
            Button("移除", role: .destructive) { if let host = forgetting { perform { try model.forget(host) } }; forgetting = nil }
        }
    }

    private func library(_ section: Section) -> some View {
        list(section)
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .background(MobileStyle.canvas)
            .navigationTitle(section.rawValue)
            .navigationBarTitleDisplayMode(.inline)
            .searchable(text: $search, prompt: section == .hosts ? "搜索名称、地址或分组" : section == .credentials ? "搜索名称或账号" : "搜索主机地址")
            .toolbar {
                if UIDevice.current.userInterfaceIdiom == .phone {
                    ToolbarItem(placement: .navigationBarLeading) {
                        Button { showingAbout = true } label: {
                            Image(systemName: "info.circle").frame(width: 44, height: 44)
                        }.accessibilityLabel("关于")
                    }
                }
                ToolbarItemGroup(placement: .navigationBarTrailing) {
                    Button { importing = true } label: {
                        Image(systemName: "qrcode.viewfinder").frame(width: 44, height: 44)
                    }.accessibilityLabel("扫码导入")
                    if section != .knownHosts {
                        Button { add(section) } label: {
                            Image(systemName: "plus").frame(width: 44, height: 44)
                        }.accessibilityLabel(section == .hosts ? "新建主机" : "新建凭据")
                    }
                }
            }
    }

    @ViewBuilder private func list(_ section: Section) -> some View {
        switch section {
        case .hosts:
            let hosts = model.workspace.hosts.filter {
                search.isEmpty || $0.name.localizedCaseInsensitiveContains(search) ||
                    $0.hostname.localizedCaseInsensitiveContains(search) ||
                    $0.username.localizedCaseInsensitiveContains(search) ||
                    $0.group.localizedCaseInsensitiveContains(search)
            }
            List {
                if hosts.isEmpty {
                    if search.isEmpty { empty("还没有主机", detail: "添加一台主机，或扫码导入电脑上的连接。", icon: "server.rack") }
                    else { noSearchResults }
                }
                ForEach(hosts) { host in
                    hostRow(host)
                        .listRowInsets(EdgeInsets(top: 5, leading: 16, bottom: 5, trailing: 16))
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                }
            }
        case .credentials:
            let credentials = model.credentials.credentials.filter {
                search.isEmpty || $0.name.localizedCaseInsensitiveContains(search) ||
                    $0.username.localizedCaseInsensitiveContains(search)
            }
            List {
                if credentials.isEmpty {
                    if search.isEmpty { empty("还没有凭据", detail: "保存登录密码与 SSH 私钥，安全地用于主机连接。", icon: "key") }
                    else { noSearchResults }
                }
                ForEach(credentials) { credential in
                    Button { editingCredential = credential } label: {
                        HStack(spacing: 12) {
                            MobileIcon(systemName: credential.kind == .password ? "lock" : "key", color: .indigo)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 4) {
                                Text(credential.name).font(.subheadline.weight(.semibold)).foregroundStyle(.primary).lineLimit(1)
                                Text(credential.kind == .password ? "登录密码" : "SSH 私钥")
                                    .font(.caption).foregroundStyle(.secondary)
                                if !credential.username.isEmpty {
                                    Text(credential.username).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                }
                            }
                            Spacer(minLength: 8)
                            Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, minHeight: 68, alignment: .leading)
                        .background(MobileStyle.panel, in: RoundedRectangle(cornerRadius: MobileStyle.radius))
                        .overlay(RoundedRectangle(cornerRadius: MobileStyle.radius).strokeBorder(MobileStyle.border, lineWidth: 0.5))
                        .contentShape(RoundedRectangle(cornerRadius: MobileStyle.radius))
                    }
                    .buttonStyle(.plain)
                    .listRowInsets(EdgeInsets(top: 5, leading: 16, bottom: 5, trailing: 16))
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                    .swipeActions { Button("删除", role: .destructive) { deletingCredential = credential } }
                }
            }
        case .knownHosts:
            let hosts = model.knownHosts.filter { search.isEmpty || $0.hostname.localizedCaseInsensitiveContains(search) }
            List {
                if hosts.isEmpty {
                    if search.isEmpty { empty("还没有信任记录", detail: "首次连接时核对服务器指纹，确认后会保存在这里。", icon: "checkmark.shield") }
                    else { noSearchResults }
                }
                ForEach(hosts) { host in
                    HStack(alignment: .top, spacing: 12) {
                        MobileIcon(systemName: "checkmark.shield", color: .teal).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 6) {
                            Text("\(host.hostname):\(host.port)").font(.subheadline.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                            Text(fingerprint(host)).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(12)
                    .background(MobileStyle.panel, in: RoundedRectangle(cornerRadius: MobileStyle.radius))
                    .overlay(RoundedRectangle(cornerRadius: MobileStyle.radius).strokeBorder(MobileStyle.border, lineWidth: 0.5))
                    .listRowInsets(EdgeInsets(top: 5, leading: 16, bottom: 5, trailing: 16))
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                    .swipeActions { Button("移除", role: .destructive) { forgetting = host } }
                }
            }
        }
    }

    private func hostRow(_ host: Host) -> some View {
        let credential = model.credentials.credentials.first { $0.id == host.credentialId }
        let username = if let credential, credential.kind == .password { credential.username } else { host.username }
        return HStack(spacing: 8) {
            MobileIcon(systemName: "server.rack").accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(host.name).font(.subheadline.weight(.semibold)).lineLimit(1)
                Text("\(username)@\(host.hostname):\(host.port)")
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                if host.credentialId != nil && credential == nil {
                    Label("缺少关联凭据", systemImage: "key")
                        .font(.caption).foregroundStyle(.orange)
                }
                if !host.group.isEmpty {
                    Label(host.group, systemImage: "folder")
                        .font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button { connectedHost = host } label: {
                Image(systemName: "terminal")
                    .font(.body.weight(.medium))
                    .frame(width: 44, height: 44)
                    .foregroundStyle(MobileStyle.accent)
                    .background(MobileStyle.accent.opacity(0.1), in: RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("连接 \(host.name)")
            Menu {
                Button { editingHost = host } label: { Label("编辑", systemImage: "pencil") }
                Button(role: .destructive) { deletingHost = host } label: { Label("删除", systemImage: "trash") }
            } label: {
                Image(systemName: "ellipsis").font(.body.weight(.semibold))
                    .foregroundStyle(.secondary).frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(host.name) 的更多操作")
        }
        .padding(12)
        .background(MobileStyle.panel, in: RoundedRectangle(cornerRadius: MobileStyle.radius))
        .overlay(RoundedRectangle(cornerRadius: MobileStyle.radius).strokeBorder(MobileStyle.border, lineWidth: 0.5))
    }

    private var noSearchResults: some View {
        VStack(spacing: 0) {
            empty("未找到结果", detail: "试试其他搜索词，或清除搜索查看全部。", icon: "magnifyingglass")
            Button("清除搜索") { search = "" }
                .buttonStyle(.bordered).frame(minHeight: 44)
        }
        .frame(maxWidth: .infinity)
        .padding(.bottom, 24)
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }

    private func empty(_ title: String, detail: String, icon: String) -> some View {
        VStack(spacing: 12) {
            MobileIcon(systemName: icon)
            VStack(spacing: 6) {
                Text(title).font(.headline)
                Text(detail).font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 24)
        .padding(.vertical, 40)
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }

    private func add(_ section: Section) {
        if section == .hosts { editingHost = .new() }
        else { editingCredential = Credential(kind: .password, id: UUID().uuidString, name: "", username: "") }
    }

    private func perform(_ operation: () throws -> Void) { do { try operation() } catch { model.error = error.localizedDescription } }
}
