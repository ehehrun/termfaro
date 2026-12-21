import CryptoKit
import Foundation

@main
struct StorageTests {
    static func main() throws {
        let parent = FileManager.default.temporaryDirectory.appendingPathComponent("termfaro-ios-tests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: parent) }
        var count = 0

        func test(_ name: String, _ body: (URL) throws -> Void) throws {
            let root = parent.appendingPathComponent(UUID().uuidString)
            try body(root)
            count += 1
            print("PASS \(name)")
        }

        try test("brand folder migration preserves the device key, ciphertext and records exactly once") { root in
            let legacy = root.appendingPathComponent("Termato", isDirectory: true)
            let original = try EncryptedStore(root: legacy)
            var host = Host.new(); host.name = "Existing"; host.hostname = "preserved.test"
            host.credentialId = "password"; host.startupCommand = "cd '/srv/原文'\r\npwd"
            var workspace = Workspace(); workspace.hosts = [host]
            var credentials = CredentialStore()
            credentials.credentials = [Credential(kind: .password, id: "password", name: "Original", username: "alice")]
            credentials.passwords = ["password": "original-secret"]
            let known = [KnownHost(hostname: host.hostname, port: host.port, keyType: 6, key: Data([1, 2, 3]).base64EncodedString())]
            try original.save(workspace); try original.save(credentials); try original.saveKnownHosts(known)
            let paths = [".security/device.key", "data/\(EncryptedStore.workspaceName)", "data/\(EncryptedStore.credentialsName)", "data/\(EncryptedStore.knownHostsName)"]
            let bytes = try paths.map { try Data(contentsOf: legacy.appendingPathComponent($0)) }
            let current = try EncryptedStore.applicationRoot(in: root)
            try require(current.lastPathComponent == "Termfaro" && !FileManager.default.fileExists(atPath: legacy.path), "old application folder was not moved")
            for (path, original) in zip(paths, bytes) {
                try require(try Data(contentsOf: current.appendingPathComponent(path)) == original, "migration rewrote existing key or ciphertext")
            }
            let reopened = try EncryptedStore(root: current)
            try require(try reopened.workspace() == workspace && reopened.credentials() == credentials && reopened.knownHosts() == known, "migration lost records or credential bindings")
            try require(try EncryptedStore.applicationRoot(in: root) == current, "migration did not remain committed")
        }

        try test("brand migration refuses conflicting stores without merging or overwriting either key") { root in
            let legacy = root.appendingPathComponent("Termato", isDirectory: true)
            let current = root.appendingPathComponent("Termfaro", isDirectory: true)
            try EncryptedStore(root: legacy).save(Workspace())
            try EncryptedStore(root: current).save(Workspace())
            let oldKey = try Data(contentsOf: legacy.appendingPathComponent(".security/device.key"))
            let newKey = try Data(contentsOf: current.appendingPathComponent(".security/device.key"))
            try rejects { _ = try EncryptedStore.applicationRoot(in: root) }
            try require(try Data(contentsOf: legacy.appendingPathComponent(".security/device.key")) == oldKey, "old key overwritten on conflict")
            try require(try Data(contentsOf: current.appendingPathComponent(".security/device.key")) == newKey, "new key overwritten on conflict")
            _ = try EncryptedStore(root: legacy).workspace(); _ = try EncryptedStore(root: current).workspace()
        }

        try test("brand migration rejects symlinks and does not create a replacement store") { root in
            let original = root.appendingPathComponent("original", isDirectory: true)
            try EncryptedStore(root: original).save(Workspace())
            let key = try Data(contentsOf: original.appendingPathComponent(".security/device.key"))
            let legacy = root.appendingPathComponent("Termato", isDirectory: true)
            let current = root.appendingPathComponent("Termfaro", isDirectory: true)
            try FileManager.default.createSymbolicLink(at: legacy, withDestinationURL: original)
            try rejects { _ = try EncryptedStore.applicationRoot(in: root) }
            try require(!FileManager.default.fileExists(atPath: current.path), "symlink migration created a replacement store")
            try require(try Data(contentsOf: original.appendingPathComponent(".security/device.key")) == key, "symlink target changed")
            try FileManager.default.removeItem(at: legacy)
            try FileManager.default.moveItem(at: original, to: legacy)
            try FileManager.default.createSymbolicLink(at: current, withDestinationURL: legacy)
            try rejects { _ = try EncryptedStore.applicationRoot(in: root) }
            try require(try Data(contentsOf: legacy.appendingPathComponent(".security/device.key")) == key, "destination symlink changed original key")
        }

        try test("cold start, encryption and reopening preserve complete Host fields") { root in
            let store = try EncryptedStore(root: root)
            var workspace = Workspace()
            var host = Host.new()
            host.name = "Server"; host.hostname = "example.test"; host.username = "alice"
            host.identityFile = "/old/key"; host.proxyJump = "bastion"; host.credentialId = "credential-1"
            host.jumpserver = JumpServerTarget(asset: "asset", username: "root")
            host.tags = ["one", "two"]; host.group = "group"; host.note = "memo"; host.favorite = true
            host.icon = "debian"; host.detectedIcon = "linux"; host.lastUsedAt = 1234567890
            host.startupCommand = "printf '%s\\n' 'startup 原文'\r\npwd"
            host.idleTimeoutMinutes = 45
            host.theme = .custom(CustomTheme(id: "custom:one", name: "Theme", colorScheme: "dark", style: ["--bg": "#111111"]))
            workspace.hosts = [host]
            workspace.groups = [HostGroup(name: "empty", icon: "folder", color: nil)]
            try store.save(workspace)
            let reopened = try EncryptedStore(root: root)
            try require(try reopened.workspace() == workspace, "workspace round trip lost fields")
            let bytes = try Data(contentsOf: root.appendingPathComponent("data/\(EncryptedStore.workspaceName)"))
            try require(!bytes.contains(Data("example.test".utf8)), "host leaked in ciphertext")
            let keyPath = root.appendingPathComponent(".security/device.key").path
            let attrs = try FileManager.default.attributesOfItem(atPath: keyPath)
            try require((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600, "device key mode")
        }

        try test("credentials encrypt actual passwords and private_keys with original fields") { root in
            let store = try EncryptedStore(root: root)
            var value = CredentialStore()
            value.credentials = [Credential(kind: .sshKey, id: "key", name: "Key", username: "alice", identityFile: "", storedPrivateKey: true, publicKey: "public"),
                                 Credential(kind: .password, id: "password", name: "Password", username: "alice")]
            value.passwords = ["password": "DO_NOT_LEAK_PASSWORD"]
            value.privateKeys = ["key": "DO_NOT_LEAK_PRIVATE_KEY"]
            try store.save(value)
            try require(try EncryptedStore(root: root).credentials() == value, "credential round trip")
            let encoded = try JSONSerialization.jsonObject(with: JSONEncoder().encode(value)) as! [String: Any]
            try require(encoded["private_keys"] != nil && encoded["privateKeys"] == nil, "renamed original secret field")
            let encrypted = try Data(contentsOf: root.appendingPathComponent("data/\(EncryptedStore.credentialsName)"))
            try require(!encrypted.contains(Data("DO_NOT_LEAK".utf8)), "credential plaintext leaked")
        }

        try test("tampered ciphertext fails and remains unchanged") { root in
            let store = try EncryptedStore(root: root)
            try store.save(Workspace())
            let path = root.appendingPathComponent("data/\(EncryptedStore.workspaceName)")
            var broken = try Data(contentsOf: path); broken[broken.count - 1] ^= 1
            try broken.write(to: path)
            try rejects { _ = try EncryptedStore(root: root) }
            try require(try Data(contentsOf: path) == broken, "damaged ciphertext replaced")
        }

        try test("missing device key never creates a replacement for existing data") { root in
            let store = try EncryptedStore(root: root)
            try store.save(Workspace())
            let key = root.appendingPathComponent(".security/device.key")
            try FileManager.default.removeItem(at: key)
            try rejects { _ = try EncryptedStore(root: root) }
            try require(!FileManager.default.fileExists(atPath: key.path), "missing key regenerated")
        }

        try test("staged ciphertext alone prevents regenerating a missing key and remains untouched") { root in
            let staging = root.appendingPathComponent(".import-staging")
            try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
            let cipher = try AES.GCM.seal(JSONEncoder().encode(Workspace()), using: SymmetricKey(size: .bits256)).combined!
            let path = staging.appendingPathComponent(EncryptedStore.workspaceName)
            try cipher.write(to: path)
            try rejects { _ = try EncryptedStore(root: root) }
            try require(!FileManager.default.fileExists(atPath: root.appendingPathComponent(".security/device.key").path), "staged ciphertext caused a replacement key")
            try require(try Data(contentsOf: path) == cipher, "staged ciphertext was deleted or replaced")
        }

        try test("an empty staging directory does not prevent legitimate first initialization") { root in
            try FileManager.default.createDirectory(at: root.appendingPathComponent(".import-staging"), withIntermediateDirectories: true)
            _ = try EncryptedStore(root: root)
            try require(try Data(contentsOf: root.appendingPathComponent(".security/device.key")).count == 32, "empty staging blocked first key")
        }

        try test("wrong or truncated key fails without changing encrypted files") { root in
            let store = try EncryptedStore(root: root)
            try store.save(Workspace())
            let key = root.appendingPathComponent(".security/device.key")
            try Data(repeating: 0, count: 32).write(to: key)
            try rejects { _ = try EncryptedStore(root: root) }
            try Data([1, 2]).write(to: key)
            try rejects { _ = try EncryptedStore(root: root) }
            try require(try Data(contentsOf: key) == Data([1, 2]), "damaged key replaced")
        }

        try test("nonregular payload and failed write remain explicit failures") { root in
            let store = try EncryptedStore(root: root)
            let path = root.appendingPathComponent("data/\(EncryptedStore.workspaceName)")
            try FileManager.default.createDirectory(at: path, withIntermediateDirectories: false)
            try rejects { try store.save(Workspace()) }
            try rejects { _ = try EncryptedStore(root: root) }
            let entries = try FileManager.default.contentsOfDirectory(atPath: path.deletingLastPathComponent().path)
            try require(entries == [EncryptedStore.workspaceName], "failed write left temporary data")
        }

        try test("symbolic-link payload is rejected without touching its target") { root in
            let store = try EncryptedStore(root: root)
            let target = root.appendingPathComponent("original")
            try Data("preserve".utf8).write(to: target)
            let path = root.appendingPathComponent("data/\(EncryptedStore.workspaceName)")
            try FileManager.default.createSymbolicLink(at: path, withDestinationURL: target)
            try rejects { try store.save(Workspace()) }
            try require(try String(contentsOf: target, encoding: .utf8) == "preserve", "symlink target changed")
        }
        try test("desktop JSON fixture retains optional collections, original fields and null checks") { _ in
            let fixture = Data(##"{"version":1,"hosts":[{"id":"h","name":"Host","hostname":"host.test","port":22,"username":"root","group":"g","tags":["a"],"identityFile":"/original/key","credentialId":"key","jumpserver":{"asset":"asset","username":"user"},"proxyJump":"jump","note":"memo","favorite":true,"theme":{"id":"custom:test","name":"Custom","colorScheme":"dark","style":{"--bg":"#112233"}},"createdAt":1000,"lastUsedAt":2000,"icon":"debian","detectedIcon":"linux"}],"snippets":[{"id":"s","name":"Snippet","command":"pwd","group":"g","hostIds":["h"],"icon":"code"}],"tunnels":[{"id":"t","name":"Tunnel","hostId":"h","kind":"local","listenPort":8080,"destinationHost":"localhost","destinationPort":80}],"groups":[{"name":"g","icon":"folder","color":"#123456"}],"localTerminals":[{"id":"l","name":"Local","group":"g","workingDirectory":"/tmp","startupCommand":"pwd","favorite":false,"theme":"system","createdAt":1000}],"serialConnections":[{"id":"r","name":"Serial","group":"g","port":"COM2","baudRate":115200,"dataBits":8,"stopBits":1,"parity":"none","flowControl":"none","charset":"utf8","lineEnding":"crlf","localEcho":false,"favorite":true}],"savedWorkspaces":[{"id":"w","name":"Workspace","group":"g","favorite":false,"root":{"type":"split","direction":"row","ratio":0.5,"first":{"type":"leaf","kind":"ssh","profileId":"h","title":"Host"},"second":{"type":"leaf","kind":"serial","profileId":"r","title":"Serial"}},"focusedIndex":0}],"healthScans":[{"id":"scan","name":"Scan","hostIds":["h"],"checks":{"cpu":null,"memory":{"warning":80,"critical":90},"disk":null,"docker":null,"nginx":null,"ports":[22]},"overrides":[] }]}"##.utf8)
            let value = try JSONDecoder().decode(Workspace.self, from: fixture)
            let original = try JSONSerialization.jsonObject(with: fixture) as! NSDictionary
            let saved = try JSONSerialization.jsonObject(with: JSONEncoder().encode(value)) as! NSDictionary
            try require(original == saved, "desktop serialization fields changed")
        }
        try test("trusted host keys persist in encrypted data independently of workspace") { root in
            let store = try EncryptedStore(root: root)
            let known = [KnownHost(hostname: "example.test", port: 2222, keyType: 6, key: Data([1, 2, 3]).base64EncodedString())]
            try store.saveKnownHosts(known)
            try require(try EncryptedStore(root: root).knownHosts() == known, "host trust lost on reopening")
        }
        print("\(count) native storage tests passed")
    }

    static func require(_ condition: @autoclosure () throws -> Bool, _ message: String) throws {
        if try !condition() { throw StoreError.invalid(message) }
    }

    static func rejects(_ body: () throws -> Void) throws {
        do { try body() } catch { return }
        throw StoreError.invalid("Expected a real failure")
    }
}
