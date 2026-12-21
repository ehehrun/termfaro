import Foundation

struct Host: Codable, Identifiable, Equatable, Sendable {
    var id: String
    var name: String
    var hostname: String
    var port: Int
    var username: String
    var group: String
    var tags: [String]
    var identityFile: String
    var credentialId: String?
    var jumpserver: JumpServerTarget?
    var jumpserverMenu: Bool? = nil
    var proxyJump: String
    var note: String
    var favorite: Bool
    var theme: AppTheme?
    var createdAt: Double?
    var lastUsedAt: Double?
    var icon: String?
    var detectedIcon: String?
    var startupCommand: String? = nil
    var idleTimeoutMinutes: Int? = nil

    static func new() -> Host {
        Host(id: UUID().uuidString, name: "", hostname: "", port: 22, username: "", group: "",
             tags: [], identityFile: "", proxyJump: "", note: "", favorite: false,
             createdAt: Date().timeIntervalSince1970 * 1000)
    }

    func validate() throws {
        if let minutes = idleTimeoutMinutes, !(0...1440).contains(minutes) {
            throw StoreError.invalid("空闲自动断开时间需要为 0–1440 分钟，0 表示关闭。")
        }
        guard !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !hostname.isEmpty, !username.isEmpty, (1...65535).contains(port),
              !hostname.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
              !username.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else {
            throw StoreError.invalid("名称、主机地址、用户名不能为空，端口须为 1–65535。")
        }
    }
}

struct JumpServerTarget: Codable, Equatable, Sendable { var asset: String; var username: String }

enum AppTheme: Codable, Equatable, Sendable {
    case builtin(String)
    case custom(CustomTheme)

    init(from decoder: Decoder) throws {
        let value = try decoder.singleValueContainer()
        if let name = try? value.decode(String.self) { self = .builtin(name) }
        else { self = .custom(try value.decode(CustomTheme.self)) }
    }

    func encode(to encoder: Encoder) throws {
        var value = encoder.singleValueContainer()
        switch self {
        case .builtin(let name): try value.encode(name)
        case .custom(let theme): try value.encode(theme)
        }
    }
}

struct CustomTheme: Codable, Equatable, Sendable {
    var id: String
    var name: String
    var colorScheme: String
    var style: [String: String]
}

struct Credential: Codable, Identifiable, Equatable, Sendable {
    enum Kind: String, Codable, Sendable { case sshKey, password }
    var kind: Kind
    var id: String
    var name: String
    var username: String
    var identityFile: String?
    var storedPrivateKey: Bool?
    var publicKey: String?
}

struct CredentialStore: Codable, Equatable, Sendable {
    var version = 1
    var credentials: [Credential] = []
    var passwords: [String: String] = [:]
    var privateKeys: [String: String] = [:]

    enum CodingKeys: String, CodingKey { case version, credentials, passwords; case privateKeys = "private_keys" }

    init() {}
    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        version = try values.decode(Int.self, forKey: .version)
        credentials = try values.decode([Credential].self, forKey: .credentials)
        passwords = try values.decode([String: String].self, forKey: .passwords)
        privateKeys = try values.decodeIfPresent([String: String].self, forKey: .privateKeys) ?? [:]
    }
}

struct Workspace: Codable, Equatable, Sendable {
    var version = 1
    var hosts: [Host] = []
    var snippets: [Snippet] = []
    var tunnels: [Tunnel] = []
    var groups: [HostGroup]?
    var localTerminals: [LocalTerminal]?
    var serialConnections: [SerialConnection]?
    var savedWorkspaces: [SavedWorkspace]?
    var healthScans: [HealthScanTask]?
}

struct Snippet: Codable, Equatable, Sendable {
    var id: String; var name: String; var command: String; var group: String
    var hostIds: [String]?; var icon: String?
}
struct Tunnel: Codable, Equatable, Sendable {
    var id: String; var name: String; var hostId: String; var kind: String
    var listenPort: Int; var destinationHost: String; var destinationPort: Int
}
struct HostGroup: Codable, Equatable, Sendable { var name: String; var icon: String; var color: String? }
struct LocalTerminal: Codable, Equatable, Sendable {
    var id: String; var name: String; var group: String; var workingDirectory: String
    var startupCommand: String; var favorite: Bool; var theme: AppTheme?
    var createdAt: Double?; var lastUsedAt: Double?
}
struct SerialConnection: Codable, Equatable, Sendable {
    var id: String; var name: String; var group: String; var port: String; var baudRate: Int
    var dataBits: Int; var stopBits: Int; var parity: String; var flowControl: String
    var charset: String; var lineEnding: String; var localEcho: Bool; var favorite: Bool
    var theme: AppTheme?; var createdAt: Double?; var lastUsedAt: Double?
}
indirect enum SavedWorkspaceNode: Codable, Equatable, Sendable {
    case leaf(kind: String, profileId: String, title: String)
    case split(direction: String, ratio: Double, first: SavedWorkspaceNode, second: SavedWorkspaceNode)
    enum CodingKeys: String, CodingKey { case type, kind, profileId, title, direction, ratio, first, second }
    init(from decoder: Decoder) throws {
        let v = try decoder.container(keyedBy: CodingKeys.self)
        switch try v.decode(String.self, forKey: .type) {
        case "leaf": self = .leaf(kind: try v.decode(String.self, forKey: .kind), profileId: try v.decode(String.self, forKey: .profileId), title: try v.decode(String.self, forKey: .title))
        case "split": self = .split(direction: try v.decode(String.self, forKey: .direction), ratio: try v.decode(Double.self, forKey: .ratio), first: try v.decode(Self.self, forKey: .first), second: try v.decode(Self.self, forKey: .second))
        default: throw DecodingError.dataCorruptedError(forKey: .type, in: v, debugDescription: "未知工作区节点类型。")
        }
    }
    func encode(to encoder: Encoder) throws {
        var v = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .leaf(let kind, let profileId, let title):
            try v.encode("leaf", forKey: .type); try v.encode(kind, forKey: .kind)
            try v.encode(profileId, forKey: .profileId); try v.encode(title, forKey: .title)
        case .split(let direction, let ratio, let first, let second):
            try v.encode("split", forKey: .type); try v.encode(direction, forKey: .direction)
            try v.encode(ratio, forKey: .ratio); try v.encode(first, forKey: .first); try v.encode(second, forKey: .second)
        }
    }
}
struct SavedWorkspace: Codable, Equatable, Sendable {
    var id: String; var name: String; var group: String; var favorite: Bool
    var root: SavedWorkspaceNode; var focusedIndex: Int; var createdAt: Double?; var lastUsedAt: Double?
}
struct HealthThreshold: Codable, Equatable, Sendable { var warning: Double; var critical: Double }
struct HealthDisk: Codable, Equatable, Sendable { var warning: Double; var critical: Double; var mounts: [String] }
struct HealthDocker: Codable, Equatable, Sendable { var required: [String]; var ignored: [String]; var restartWarning: Int; var restartWindowSeconds: Int }
struct HealthNginx: Codable, Equatable, Sendable { var kind: String; var name: String; var url: String; var expectedStatus: Int }
struct HealthScanChecks: Codable, Equatable, Sendable {
    var cpu: HealthThreshold?; var memory: HealthThreshold?; var disk: HealthDisk?
    var docker: HealthDocker?; var nginx: HealthNginx?; var ports: [Int]
    enum CodingKeys: String, CodingKey { case cpu, memory, disk, docker, nginx, ports }
    func encode(to encoder: Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(cpu, forKey: .cpu); try values.encode(memory, forKey: .memory)
        try values.encode(disk, forKey: .disk); try values.encode(docker, forKey: .docker)
        try values.encode(nginx, forKey: .nginx); try values.encode(ports, forKey: .ports)
    }
}
struct HealthOverride: Codable, Equatable, Sendable { var hostId: String; var checks: HealthScanChecks }
struct HealthScanTask: Codable, Equatable, Sendable {
    var id: String; var name: String; var hostIds: [String]; var checks: HealthScanChecks; var overrides: [HealthOverride]
}

struct KnownHost: Codable, Identifiable, Equatable, Sendable {
    var hostname: String
    var port: Int
    var keyType: Int
    var key: String
    var id: String { "\(hostname):\(port)" }
}
