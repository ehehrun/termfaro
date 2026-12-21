import CryptoKit
import Foundation
import Darwin

enum StoreError: LocalizedError {
    case invalid(String)
    var errorDescription: String? {
        switch self { case .invalid(let message): return message }
    }
}

enum ImportCommitError: LocalizedError {
    case committed(String)
    var errorDescription: String? {
        switch self { case .committed(let message): return message }
    }
}

final class EncryptedStore: @unchecked Sendable {
    static let workspaceName = "a15b20ae-fd03-4171-b4f6-5f5a358fbb2c.tto"
    static let credentialsName = "3c5c1213-0219-4a85-a156-f21bcc7426f4.tto"
    static let knownHostsName = "a09a29b2-a0a5-43ba-9c39-3dd1927be7cb.tto"
    let root: URL
    private let dataDirectory: URL
    private let key: SymmetricKey
    private let files = FileManager.default
    private let lock = NSRecursiveLock()

    static func applicationRoot(in support: URL) throws -> URL {
        let current = support.appendingPathComponent("Termfaro", isDirectory: true)
        let legacy = support.appendingPathComponent("Termato", isDirectory: true)
        let legacyExists = try storageDirectoryExists(legacy)
        let currentExists = try storageDirectoryExists(current)
        if legacyExists {
            guard !currentExists else {
                throw StoreError.invalid("新旧应用数据目录同时存在；原有数据已保留，请先处理目录冲突。")
            }
            // Move the device key and every ciphertext together, without decrypting or replacing them.
            guard renameatx_np(AT_FDCWD, legacy.path, AT_FDCWD, current.path, UInt32(RENAME_EXCL)) == 0 else {
                throw posixError()
            }
            try syncDirectory(support)
        }
        return current
    }

    private static func storageDirectoryExists(_ path: URL) throws -> Bool {
        var metadata = stat()
        guard lstat(path.path, &metadata) == 0 else {
            if errno == ENOENT { return false }
            throw posixError()
        }
        guard metadata.st_mode & S_IFMT == S_IFDIR else {
            throw StoreError.invalid("应用数据路径不是普通目录：\(path.lastPathComponent)")
        }
        return true
    }

    init(root: URL) throws {
        self.root = root
        let directory = root.appendingPathComponent("data", isDirectory: true)
        dataDirectory = directory
        let security = root.appendingPathComponent(".security", isDirectory: true)
        let keyURL = security.appendingPathComponent("device.key")
        let payloads = [Self.workspaceName, Self.credentialsName, Self.knownHostsName]
        let staging = root.appendingPathComponent(".import-staging", isDirectory: true)
        let hasData = [directory, staging].contains { folder in
            payloads.contains { FileManager.default.fileExists(atPath: folder.appendingPathComponent($0).path) }
        }

        if FileManager.default.fileExists(atPath: keyURL.path) {
            try Self.requireRegularFile(keyURL)
            let bytes = try Data(contentsOf: keyURL)
            guard bytes.count == 32 else { throw StoreError.invalid("设备密钥损坏；原有加密数据已保留。") }
            key = SymmetricKey(data: bytes)
        } else {
            guard !hasData else { throw StoreError.invalid("已有加密数据的设备密钥缺失；不会创建替代密钥。") }
            try Self.createDirectory(security)
            var securityURL = security
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try securityURL.setResourceValues(values)
            let generated = SymmetricKey(size: .bits256)
            let bytes = generated.withUnsafeBytes { Data($0) }
            try Self.writeFile(bytes, to: keyURL, exclusive: true, excludeFromBackup: true)
            key = generated
        }
        try Self.createDirectory(dataDirectory)
        // Validate every existing core payload before any new business write.
        if hasData {
            if files.fileExists(atPath: url(Self.workspaceName).path) { let _: Workspace = try read(Self.workspaceName) }
            if files.fileExists(atPath: url(Self.credentialsName).path) { let _: CredentialStore = try read(Self.credentialsName) }
            if files.fileExists(atPath: url(Self.knownHostsName).path) { let _: [KnownHost] = try read(Self.knownHostsName) }
        }
    }

    func workspace() throws -> Workspace {
        lock.lock(); defer { lock.unlock() }
        if !files.fileExists(atPath: url(Self.workspaceName).path) { return Workspace() }
        let value: Workspace = try read(Self.workspaceName)
        guard value.version == 1 else { throw StoreError.invalid("不支持的工作区版本 \(value.version)。") }
        return value
    }

    func credentials() throws -> CredentialStore {
        lock.lock(); defer { lock.unlock() }
        if !files.fileExists(atPath: url(Self.credentialsName).path) { return CredentialStore() }
        let value: CredentialStore = try read(Self.credentialsName)
        guard value.version == 1 else { throw StoreError.invalid("不支持的凭据版本 \(value.version)。") }
        return value
    }

    func knownHosts() throws -> [KnownHost] {
        lock.lock(); defer { lock.unlock() }
        if !files.fileExists(atPath: url(Self.knownHostsName).path) { return [] }
        return try read(Self.knownHostsName)
    }

    func save(_ workspace: Workspace) throws {
        lock.lock(); defer { lock.unlock() }; try write(workspace, name: Self.workspaceName, directory: dataDirectory)
    }
    func save(_ credentials: CredentialStore) throws {
        lock.lock(); defer { lock.unlock() }; try write(credentials, name: Self.credentialsName, directory: dataDirectory)
    }
    func saveKnownHosts(_ knownHosts: [KnownHost]) throws {
        lock.lock(); defer { lock.unlock() }; try write(knownHosts, name: Self.knownHostsName, directory: dataDirectory)
    }

    func commitImport(workspace: Workspace, credentials: CredentialStore,
                      expectedWorkspace: Workspace, expectedCredentials: CredentialStore) throws -> String? {
        lock.lock(); defer { lock.unlock() }
        guard try self.workspace() == expectedWorkspace, try self.credentials() == expectedCredentials else {
            throw StoreError.invalid("本机数据在预览后已更改，请重新扫描并确认。")
        }
        try Task.checkCancellation()
        if workspace == expectedWorkspace, credentials == expectedCredentials { return nil }
        let staging = root.appendingPathComponent(".import-staging", isDirectory: true)
        if files.fileExists(atPath: staging.path) {
            let values = try staging.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
            guard values.isDirectory == true, values.isSymbolicLink != true else { throw StoreError.invalid("导入暂存路径不是普通目录。") }
            try files.removeItem(at: staging)
        }
        do {
            try files.copyItem(at: dataDirectory, to: staging)
            try Self.createDirectory(staging)
            try write(workspace, name: Self.workspaceName, directory: staging)
            try write(credentials, name: Self.credentialsName, directory: staging)
            let verifiedWorkspace: Workspace = try read(Self.workspaceName, directory: staging)
            let verifiedCredentials: CredentialStore = try read(Self.credentialsName, directory: staging)
            guard verifiedWorkspace == workspace, verifiedCredentials == credentials else { throw StoreError.invalid("导入暂存校验失败。") }
            try Self.syncDirectory(staging)
            try Task.checkCancellation()
            guard renameatx_np(AT_FDCWD, staging.path, AT_FDCWD, dataDirectory.path, UInt32(RENAME_SWAP)) == 0 else {
                throw Self.posixError()
            }
        } catch {
            if files.fileExists(atPath: staging.path) {
                do { try files.removeItem(at: staging) }
                catch let cleanup { throw StoreError.invalid("\(error.localizedDescription)；导入暂存清理失败：\(cleanup.localizedDescription)") }
            }
            throw error
        }
        // After the swap the new data is authoritative, including on a later cleanup failure.
        do { try Self.syncDirectory(root) }
        catch { throw ImportCommitError.committed("导入已提交，但持久化确认失败；未向电脑报告成功：\(error.localizedDescription)") }
        do { try files.removeItem(at: staging) }
        catch { return "导入成功，但旧密文目录清理失败：\(error.localizedDescription)" }
        return nil
    }

    private func url(_ name: String) -> URL { dataDirectory.appendingPathComponent(name) }

    private func read<Value: Decodable>(_ name: String) throws -> Value {
        try read(name, directory: dataDirectory)
    }

    private func read<Value: Decodable>(_ name: String, directory: URL) throws -> Value {
        let path = directory.appendingPathComponent(name)
        try Self.requireRegularFile(path)
        let attributes = try files.attributesOfItem(atPath: path.path)
        guard let size = attributes[.size] as? NSNumber, size.int64Value <= 16 * 1024 * 1024 else {
            throw StoreError.invalid("加密文件超过 16 MiB 上限：\(name)")
        }
        let box = try AES.GCM.SealedBox(combined: Data(contentsOf: path))
        let plaintext = try AES.GCM.open(box, using: key)
        return try JSONDecoder().decode(Value.self, from: plaintext)
    }

    private func write<Value: Encodable>(_ value: Value, name: String, directory: URL) throws {
        let plaintext = try JSONEncoder().encode(value)
        guard plaintext.count <= 16 * 1024 * 1024 - 28 else { throw StoreError.invalid("数据超过 16 MiB 上限。") }
        let box = try AES.GCM.seal(plaintext, using: key)
        guard let ciphertext = box.combined else { throw StoreError.invalid("AES-GCM 未生成完整密文。") }
        let destination = directory.appendingPathComponent(name)
        if files.fileExists(atPath: destination.path) { try Self.requireRegularFile(destination) }
        let temporary = directory.appendingPathComponent(".\(UUID().uuidString).tmp")
        do {
            try Self.writeFile(ciphertext, to: temporary, exclusive: true, excludeFromBackup: false)
            guard rename(temporary.path, destination.path) == 0 else { throw Self.posixError() }
        } catch {
            if files.fileExists(atPath: temporary.path) {
                do { try files.removeItem(at: temporary) }
                catch let cleanup { throw StoreError.invalid("\(error.localizedDescription)；临时密文清理失败：\(cleanup.localizedDescription)") }
            }
            throw error
        }
    }

    private static func createDirectory(_ path: URL) throws {
        try FileManager.default.createDirectory(at: path, withIntermediateDirectories: true,
                                               attributes: [.posixPermissions: 0o700])
        let values = try path.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
        guard values.isDirectory == true, values.isSymbolicLink != true else { throw StoreError.invalid("数据目录不是普通目录：\(path.path)") }
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path.path)
        #if os(iOS)
        try FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: path.path)
        #endif
    }

    private static func requireRegularFile(_ path: URL) throws {
        let values = try path.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
        guard values.isRegularFile == true, values.isSymbolicLink != true else { throw StoreError.invalid("不是普通加密文件：\(path.lastPathComponent)") }
    }

    private static func writeFile(_ bytes: Data, to path: URL, exclusive: Bool, excludeFromBackup: Bool) throws {
        let descriptor = open(path.path, O_WRONLY | O_CREAT | O_NOFOLLOW | (exclusive ? O_EXCL : O_TRUNC), 0o600)
        guard descriptor >= 0 else { throw posixError() }
        let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        #if os(iOS)
        try FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: path.path)
        #endif
        if excludeFromBackup {
            var excluded = path
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try excluded.setResourceValues(values)
        }
        try handle.write(contentsOf: bytes)
        try handle.synchronize()
        try handle.close()
    }

    private static func posixError() -> Error { NSError(domain: NSPOSIXErrorDomain, code: Int(errno)) }

    private static func syncDirectory(_ path: URL) throws {
        let descriptor = open(path.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
        guard descriptor >= 0 else { throw posixError() }
        defer { close(descriptor) }
        guard fsync(descriptor) == 0, fcntl(descriptor, F_FULLFSYNC) == 0 else { throw posixError() }
    }
}
