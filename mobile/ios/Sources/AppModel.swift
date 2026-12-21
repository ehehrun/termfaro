import CryptoKit
import Foundation
import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    @Published private(set) var workspace = Workspace()
    @Published private(set) var credentials = CredentialStore()
    @Published private(set) var knownHosts: [KnownHost] = []
    @Published var error: String?
    @Published private(set) var ready = false
    private var store: EncryptedStore?

    init() { open() }

    func open() {
        do {
            let root = try EncryptedStore.applicationRoot(in: .applicationSupportDirectory)
            let opened = try EncryptedStore(root: root)
            let workspace = try opened.workspace()
            let credentials = try opened.credentials()
            let knownHosts = try opened.knownHosts()
            store = opened
            self.workspace = workspace
            self.credentials = credentials
            self.knownHosts = knownHosts
            ready = true
            error = nil
        } catch { self.error = error.localizedDescription }
    }

    func save(host: Host) throws {
        try host.validate()
        var value = workspace
        if let index = value.hosts.firstIndex(where: { $0.id == host.id }) { value.hosts[index] = host }
        else { value.hosts.append(host) }
        try requireStore().save(value)
        workspace = value
    }

    func delete(host: Host) throws {
        var value = workspace
        value.hosts.removeAll { $0.id == host.id }
        try requireStore().save(value)
        workspace = value
    }

    func save(credential: Credential, secret: String) throws {
        guard !credential.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              credential.name.utf8.count <= 160,
              !credential.name.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
              credential.username.utf8.count <= 256,
              !credential.username.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else {
            throw StoreError.invalid("凭据名称须为 1–160 字节，用户名不超过 256 字节，不能含控制字符。")
        }
        var value = credentials
        if credential.kind == .password {
            guard !credential.username.isEmpty else { throw StoreError.invalid("密码凭据需要用户名。") }
            guard secret.utf8.count <= 1022, !secret.contains("\0"), !secret.contains("\r"), !secret.contains("\n") else {
                throw StoreError.invalid("密码不能超过 1022 字节或包含换行、NUL。")
            }
            if !secret.isEmpty { value.passwords[credential.id] = secret }
            guard value.passwords[credential.id] != nil else { throw StoreError.invalid("请输入登录密码。") }
            value.privateKeys.removeValue(forKey: credential.id)
        } else {
            if !secret.isEmpty {
                let headers = ["OPENSSH PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY", "DSA PRIVATE KEY", "PRIVATE KEY", "ENCRYPTED PRIVATE KEY"]
                guard secret.utf8.count <= 65536, !secret.contains("\0"), headers.contains(where: { secret.hasPrefix("-----BEGIN \($0)-----") }) else {
                    throw StoreError.invalid("请输入不超过 64 KiB 的 OpenSSH 或 PEM 私钥。")
                }
            }
            if !secret.isEmpty { value.privateKeys[credential.id] = secret }
            guard value.privateKeys[credential.id] != nil else { throw StoreError.invalid("请导入或粘贴私钥。") }
            value.passwords.removeValue(forKey: credential.id)
        }
        if let index = value.credentials.firstIndex(where: { $0.id == credential.id }) { value.credentials[index] = credential }
        else { value.credentials.append(credential) }
        try requireStore().save(value)
        credentials = value
    }

    func delete(credential: Credential) throws {
        var value = credentials
        value.credentials.removeAll { $0.id == credential.id }
        value.passwords.removeValue(forKey: credential.id)
        value.privateKeys.removeValue(forKey: credential.id)
        try requireStore().save(value)
        credentials = value
    }

    func trust(_ host: KnownHost) throws {
        guard !knownHosts.contains(where: { $0.hostname == host.hostname && $0.port == host.port }) else {
            throw StoreError.invalid("该主机已有信任记录；请先检查现有记录。")
        }
        var records = knownHosts
        records.append(host)
        try requireStore().saveKnownHosts(records)
        knownHosts = records
    }

    func forget(_ host: KnownHost) throws {
        var records = knownHosts
        records.removeAll { $0.id == host.id }
        try requireStore().saveKnownHosts(records)
        knownHosts = records
    }

    func connect(_ host: Host, client: SSHClient) throws {
        try host.validate()
        let credential: Credential?
        if let id = host.credentialId {
            guard let saved = credentials.credentials.first(where: { $0.id == id }) else {
                throw StoreError.invalid("主机绑定的凭据已不存在；请重新选择凭据。")
            }
            credential = saved
        } else { credential = nil }
        client.onTrust = { [weak self] record in
            guard let self else { throw StoreError.invalid("应用存储已关闭。") }
            try self.trust(record)
        }
        client.connect(host: host, credential: credential,
                       password: credential.flatMap { credentials.passwords[$0.id] },
                       privateKey: credential.flatMap { credentials.privateKeys[$0.id] }, knownHosts: knownHosts)
    }

    func previewImport(_ payload: TransferPayload) throws -> TransferImportPreview {
        try TransferImportPreview(payload: payload, workspace: workspace, credentials: credentials)
    }

    func importTransfer(_ preview: TransferImportPreview) throws -> String? {
        guard workspace == preview.workspace, credentials == preview.credentials else {
            throw StoreError.invalid("本机数据在预览后已更改，请重新扫描并确认。")
        }
        let (mergedWorkspace, mergedCredentials) = preview.merged()
        do {
            let warning = try requireStore().commitImport(workspace: mergedWorkspace, credentials: mergedCredentials,
                                                         expectedWorkspace: preview.workspace, expectedCredentials: preview.credentials)
            workspace = mergedWorkspace; credentials = mergedCredentials
            return warning
        } catch let failure as ImportCommitError {
            workspace = mergedWorkspace; credentials = mergedCredentials
            throw failure
        }
    }

    private func requireStore() throws -> EncryptedStore {
        guard ready, let store else { throw StoreError.invalid("加密存储未打开。") }
        return store
    }
}

func fingerprint(_ host: KnownHost) -> String {
    guard let key = Data(base64Encoded: host.key) else { return "无效的主机密钥" }
    return "SHA256:" + Data(SHA256.hash(data: key)).base64EncodedString().replacingOccurrences(of: "=", with: "")
}
