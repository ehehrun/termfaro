import CryptoKit
import Foundation

struct TransferOffer {
    let version: Int
    let address: String?
    let port: UInt16?
    let sessionID: String
    let id: Data
    let publicKey: P256.KeyAgreement.PublicKey
    static let peerServiceType = "_termfaro._tcp"
    var peerServiceName: String { "tf-\(sessionID)" }

    init(_ text: String) throws {
        guard text.utf8.count <= 4096, let url = URLComponents(string: text),
              (url.scheme == "termfaro" || url.scheme == "termato"), url.host == "transfer",
              url.path.isEmpty, url.fragment == nil, url.user == nil, url.password == nil, url.port == nil,
              let items = url.queryItems, Set(items.map(\.name)).count == items.count else {
            throw StoreError.invalid("这不是有效的 Termfaro 一次性传输二维码。")
        }
        let values = Dictionary(uniqueKeysWithValues: items.map { ($0.name, $0.value ?? "") })
        if values["v"] == "1", Set(values.keys) == Set(["v", "address", "port", "id", "publicKey"]) {
            guard let address = values["address"], let portText = values["port"],
                  let port = UInt16(portText), port > 0, String(port) == portText else {
                throw StoreError.invalid("二维码版本、端口或会话参数无效。")
            }
            let parts = address.split(separator: ".", omittingEmptySubsequences: false)
            guard parts.count == 4 else { throw StoreError.invalid("传输地址必须是四段 IPv4 地址。") }
            let octets = parts.compactMap { part -> UInt8? in
                guard let value = UInt8(part), String(value) == part else { return nil }; return value
            }
            guard octets.count == 4,
                  octets[0] == 10 || octets[0] == 127 || (octets[0] == 172 && (16...31).contains(octets[1])) ||
                    (octets[0] == 192 && octets[1] == 168) || (octets[0] == 169 && octets[1] == 254) else {
                throw StoreError.invalid("传输地址必须是局域网 IPv4 地址。")
            }
            version = 1; self.address = address; self.port = port
        } else if values["v"] == "2", url.scheme == "termfaro", values["transport"] == "applePeer",
                  Set(values.keys) == Set(["v", "transport", "id", "publicKey"]) {
            version = 2; address = nil; port = nil
        } else {
            throw StoreError.invalid("二维码版本或传输方式无效。")
        }
        guard let sessionID = values["id"], sessionID.count == 32,
              sessionID.allSatisfy({ "0123456789abcdef".contains($0) }),
              let encoded = values["publicKey"] else { throw StoreError.invalid("二维码版本、端口或会话参数无效。") }
        let bytes = try transferBase64Decode(encoded)
        guard bytes.count == 65, bytes.first == 4 else { throw StoreError.invalid("二维码公钥格式无效。") }
        self.publicKey = try P256.KeyAgreement.PublicKey(x963Representation: bytes)
        self.sessionID = sessionID
        self.id = try transferHexDecode(sessionID)
    }
}

struct TransferHandshake {
    let hello: Data
    let base: Data
    let key: SymmetricKey
    static let maximumFrame = 16 * 1024 * 1024
    // Version 1 keeps its original transcript so existing peers authenticate the same bytes.
    private static let legacyV1Context = Data("termato-transfer-v1\0".utf8)

    init(offer: TransferOffer, privateKey: P256.KeyAgreement.PrivateKey = .init()) throws {
        let phone = privateKey.publicKey.x963Representation
        let context = offer.version == 1 ? Self.legacyV1Context : Data("Termfaro transfer v2\0applePeer\0".utf8)
        base = context + offer.id + offer.publicKey.x963Representation + phone
        let shared = try privateKey.sharedSecretFromKeyAgreement(with: offer.publicKey)
        key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: offer.id, sharedInfo: base, outputByteCount: 32)
        struct Hello: Encodable { let version: Int; let sessionId: String; let publicKey: String }
        hello = try JSONEncoder().encode(Hello(version: offer.version, sessionId: offer.sessionID, publicKey: transferBase64Encode(phone)))
    }

    func confirmationCode(_ ciphertext: Data) throws -> String {
        struct Confirmation: Decodable { let challenge: String }
        let confirmation = try JSONDecoder().decode(Confirmation.self, from: open(ciphertext, kind: "confirm"))
        let challenge = try transferBase64Decode(confirmation.challenge)
        guard challenge.count == 32 else { throw StoreError.invalid("电脑确认挑战必须是 32 字节。") }
        let bytes = key.withUnsafeBytes { Data($0) }
        let digest = SHA256.hash(data: bytes + base + Data("confirm".utf8) + challenge)
        let number = digest.prefix(4).reduce(UInt32(0)) { ($0 << 8) | UInt32($1) } % 1_000_000
        return String(format: "%06u", number)
    }

    func seal(_ plaintext: Data, kind: String, nonce: AES.GCM.Nonce? = nil) throws -> Data {
        guard plaintext.count <= Self.maximumFrame - 28 else { throw StoreError.invalid("传输数据超过 16 MiB。") }
        let box = try AES.GCM.seal(plaintext, using: key, nonce: nonce, authenticating: base + Data(kind.utf8))
        guard let bytes = box.combined else { throw StoreError.invalid("传输加密失败。") }; return bytes
    }

    func open(_ ciphertext: Data, kind: String) throws -> Data {
        guard (28...Self.maximumFrame).contains(ciphertext.count) else { throw StoreError.invalid("传输帧大小无效。") }
        return try AES.GCM.open(AES.GCM.SealedBox(combined: ciphertext), using: key, authenticating: base + Data(kind.utf8))
    }
}

struct TransferPayload: Codable, Equatable, Sendable {
    var version: Int
    var hosts: [Host]
    var credentials: [Credential]
    var passwords: [String: String]
    var privateKeys: [String: String]
    enum CodingKeys: String, CodingKey { case version, hosts, credentials, passwords; case privateKeys = "private_keys" }

    func validate() throws {
        guard version == 1, hosts.count <= 10000, credentials.count <= 10000 else { throw StoreError.invalid("不支持的传输版本或记录数量。") }
        guard Set(hosts.map(\.id)).count == hosts.count, Set(credentials.map(\.id)).count == credentials.count else {
            throw StoreError.invalid("传输内容包含重复 ID。")
        }
        for host in hosts { try host.validate(); try validateTransferID(host.id) }
        for credential in credentials {
            try validateTransferID(credential.id)
            guard !credential.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  credential.name.utf8.count <= 160, credential.username.utf8.count <= 256,
                  !credential.name.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
                  !credential.username.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else {
                throw StoreError.invalid("传输凭据名称或用户名无效。")
            }
            if credential.kind == .password {
                guard !credential.username.isEmpty, let password = passwords[credential.id], !password.isEmpty,
                      password.utf8.count <= 1022, !password.contains("\0"), !password.contains("\r"), !password.contains("\n"),
                      credential.identityFile == nil, credential.storedPrivateKey == nil, credential.publicKey == nil else {
                    throw StoreError.invalid("密码凭据缺少有效密码或包含私钥字段：\(credential.name)")
                }
            } else {
                let headers = ["OPENSSH PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY", "DSA PRIVATE KEY", "PRIVATE KEY", "ENCRYPTED PRIVATE KEY"]
                guard credential.storedPrivateKey == true, credential.identityFile == "", let secret = privateKeys[credential.id],
                      secret.utf8.count <= 65536, !secret.contains("\0"), headers.contains(where: { secret.hasPrefix("-----BEGIN \($0)-----") }) else {
                    throw StoreError.invalid("私钥必须先保存在电脑凭据库后再传输：\(credential.name)")
                }
            }
        }
        guard Set(passwords.keys) == Set(credentials.filter { $0.kind == .password }.map(\.id)),
              Set(privateKeys.keys) == Set(credentials.filter { $0.kind == .sshKey }.map(\.id)) else {
            throw StoreError.invalid("传输秘密与所选凭据 ID 不匹配。")
        }
    }
}

struct TransferImportPreview: Sendable {
    let payload: TransferPayload
    let workspace: Workspace
    let credentials: CredentialStore
    let newHosts: [Host]
    let newCredentials: [Credential]
    let localCredentialHosts: [Host]

    var skippedHostCount: Int { payload.hosts.count - newHosts.count }
    var skippedCredentialCount: Int { payload.credentials.count - newCredentials.count }

    init(payload: TransferPayload, workspace: Workspace, credentials: CredentialStore) throws {
        try payload.validate()
        guard workspace.version == 1, credentials.version == 1 else { throw StoreError.invalid("本机数据版本不受支持。") }
        let hostIDs = Set(workspace.hosts.map(\.id))
        let credentialIDs = Set(credentials.credentials.map(\.id))
        guard hostIDs.count == workspace.hosts.count else { throw StoreError.invalid("本机主机包含重复 ID。") }
        guard credentialIDs.count == credentials.credentials.count else { throw StoreError.invalid("本机凭据包含重复 ID。") }
        let newHosts = payload.hosts.filter { !hostIDs.contains($0.id) }
        let newCredentials = payload.credentials.filter { !credentialIDs.contains($0.id) }
        let otherIDs = Set(workspace.snippets.map(\.id) + workspace.tunnels.map(\.id) +
                           (workspace.localTerminals ?? []).map(\.id) + (workspace.serialConnections ?? []).map(\.id) +
                           (workspace.savedWorkspaces ?? []).map(\.id) + (workspace.healthScans ?? []).map(\.id))
        for host in newHosts where otherIDs.contains(host.id) {
            throw StoreError.invalid("主机 ID 与本机其他记录冲突：\(host.name)")
        }
        for credential in newCredentials where credentials.passwords[credential.id] != nil || credentials.privateKeys[credential.id] != nil {
            throw StoreError.invalid("本机同 ID 已有秘密，无法覆盖：\(credential.name)")
        }
        self.payload = payload
        self.workspace = workspace
        self.credentials = credentials
        self.newHosts = newHosts
        self.newCredentials = newCredentials
        self.localCredentialHosts = newHosts.filter { host in
            guard let id = host.credentialId else { return false }
            return credentialIDs.contains(id)
        }
    }

    func merged() -> (Workspace, CredentialStore) {
        var updatedWorkspace = workspace
        updatedWorkspace.hosts.append(contentsOf: newHosts)
        var updatedCredentials = credentials
        updatedCredentials.credentials.append(contentsOf: newCredentials)
        for credential in newCredentials {
            if let password = payload.passwords[credential.id] {
                updatedCredentials.passwords[credential.id] = password
            }
            if let privateKey = payload.privateKeys[credential.id] {
                updatedCredentials.privateKeys[credential.id] = privateKey
            }
        }
        return (updatedWorkspace, updatedCredentials)
    }
}

func transferBase64Encode(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
}

func transferBase64Decode(_ value: String) throws -> Data {
    guard !value.isEmpty, value.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }) else {
        throw StoreError.invalid("Base64URL 编码无效。")
    }
    let padded = value.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/") + String(repeating: "=", count: (4 - value.count % 4) % 4)
    guard let data = Data(base64Encoded: padded), transferBase64Encode(data) == value else { throw StoreError.invalid("Base64URL 编码无效。") }
    return data
}

func transferHexDecode(_ value: String) throws -> Data {
    let bytes = Array(value.utf8)
    guard bytes.count % 2 == 0 else { throw StoreError.invalid("十六进制数据无效。") }
    var result = Data(capacity: bytes.count / 2)
    for index in stride(from: 0, to: bytes.count, by: 2) {
        guard let byte = UInt8(String(decoding: bytes[index...index + 1], as: UTF8.self), radix: 16) else { throw StoreError.invalid("十六进制数据无效。") }
        result.append(byte)
    }
    return result
}

private func validateTransferID(_ id: String) throws {
    guard !id.isEmpty, id.utf8.count <= 128, id.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || ".-_".contains($0)) }) else {
        throw StoreError.invalid("传输记录 ID 无效。")
    }
}
