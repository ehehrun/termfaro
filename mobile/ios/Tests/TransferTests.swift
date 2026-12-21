import CryptoKit
import Foundation
import Darwin
import Network
import dnssd

@main
struct TransferTests {
    struct Vector: Decodable {
        let sessionId: String; let serverPrivateKeyHex: String; let clientPrivateKeyHex: String
        let serverPublicKey: String; let clientPublicKey: String; let sharedSecretHex: String
        let baseHex: String; let keyHex: String; let code: String; let qr: String
        let confirmationPlaintext: String; let confirmationFrameHex: String
        let payload: TransferPayload; let plaintext: String; let helloProofHex: String
        let payloadFrameHex: String; let receiptPlaintext: String; let receiptFrameHex: String
    }

    static func main() async throws {
        if CommandLine.arguments.count == 4, CommandLine.arguments[1] == "--peer-smoke" {
            let qr = try String(contentsOfFile: CommandLine.arguments[2], encoding: .utf8)
            let vector = try JSONDecoder().decode(Vector.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[3])))
            try await peerSmoke(qr: qr, vector: vector)
            print("PASS actual Bonjour peer discovery, Rust/Swift authenticated transfer, committed import and receipt")
            return
        }
        guard CommandLine.arguments.count == 2 else { throw StoreError.invalid("Pass mobile/transfer/vector.json") }
        let vector = try JSONDecoder().decode(Vector.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])))
        let (offer, handshake) = try checkVector(vector, expectedVersion: 1)
        let peerURL = URL(fileURLWithPath: CommandLine.arguments[1]).deletingLastPathComponent().appendingPathComponent("vector-peer.json")
        let peerVector = try JSONDecoder().decode(Vector.self, from: Data(contentsOf: peerURL))
        let (peerOffer, peerHandshake) = try checkVector(peerVector, expectedVersion: 2)
        let legacyOffer = try TransferOffer(vector.qr.replacingOccurrences(of: "termfaro://", with: "termato://"))
        try require(legacyOffer.address == offer.address && legacyOffer.port == offer.port && legacyOffer.id == offer.id &&
                    legacyOffer.publicKey.x963Representation == offer.publicKey.x963Representation, "legacy QR changed pairing identity")
        let phoneKey = try P256.KeyAgreement.PrivateKey(rawRepresentation: transferHexDecode(vector.clientPrivateKeyHex))
        let legacyHandshake = try TransferHandshake(offer: legacyOffer, privateKey: phoneKey)
        try require(legacyHandshake.base == handshake.base, "legacy QR changed authenticated transcript")
        try require(peerOffer.address == nil && peerOffer.port == nil && peerOffer.peerServiceName == "tf-\(vector.sessionId)", "peer QR invented an IP or changed service identity")
        try require(peerHandshake.base != handshake.base, "peer transport reused legacy authentication context")
        try rejects { _ = try peerHandshake.open(transferHexDecode(vector.helloProofHex), kind: "hello") }
        try rejects { _ = try handshake.open(transferHexDecode(peerVector.confirmationFrameHex), kind: "confirm") }
        for invalid in [peerVector.qr + "&v=2", peerVector.qr + "&extra=1", peerVector.qr + "&address=127.0.0.1", peerVector.qr + "&port=1234",
                        peerVector.qr.replacingOccurrences(of: "transport=applePeer", with: "transport=lan"),
                        peerVector.qr.replacingOccurrences(of: "transport=applePeer", with: "transport=ApplePeer"),
                        peerVector.qr.replacingOccurrences(of: "v=2", with: "v=1"),
                        peerVector.qr.replacingOccurrences(of: "v=2", with: "v=3"),
                        peerVector.qr.replacingOccurrences(of: "termfaro://", with: "termato://"),
                        peerVector.qr.replacingOccurrences(of: vector.sessionId, with: vector.sessionId.uppercased()),
                        peerVector.qr.replacingOccurrences(of: "//transfer?", with: "//transfer/path?"),
                        peerVector.qr + "#fragment"] {
            try rejects { _ = try TransferOffer(invalid) }
        }
        for invalid in [vector.qr + "&v=1", vector.qr + "&extra=1", vector.qr.replacingOccurrences(of: "127.0.0.1", with: "8.8.8.8"), vector.qr.replacingOccurrences(of: "v=1", with: "v=2")] {
            try rejects { _ = try TransferOffer(invalid) }
        }
        for address in ["10.foo.1.2.3", "10..1.2.3", "10.1.2", "10.1.2.3.4", "10.01.2.3", "10.1.foo.3", "10.1.2."] {
            try rejects { _ = try TransferOffer(vector.qr.replacingOccurrences(of: "127.0.0.1", with: address)) }
        }
        print("PASS official shared vector, SAS, AEAD proof/receipt, tamper and strict QR")

        let parent = FileManager.default.temporaryDirectory.appendingPathComponent("termfaro-transfer-tests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: parent) }
        func root() -> URL { parent.appendingPathComponent(UUID().uuidString) }

        let location = root()
        let store = try EncryptedStore(root: location)
        var original = Workspace()
        original.snippets = [Snippet(id: "snippet", name: "Original", command: "pwd", group: "", hostIds: ["dangling"], icon: nil)]
        original.groups = [HostGroup(name: "Untouched", icon: "folder", color: nil)]
        try store.save(original)
        let originalCredentials = CredentialStore()
        try store.save(originalCredentials)
        let trusted = [KnownHost(hostname: "local.test", port: 22, keyType: 6, key: Data([1, 2]).base64EncodedString())]
        try store.saveKnownHosts(trusted)
        let trustPath = location.appendingPathComponent("data/\(EncryptedStore.knownHostsName)")
        let trustBytes = try Data(contentsOf: trustPath)
        let keyPath = location.appendingPathComponent(".security/device.key")
        let keyBytes = try Data(contentsOf: keyPath)
        let merged = try TransferImportPreview(payload: vector.payload, workspace: original, credentials: originalCredentials).merged()
        try require(try store.commitImport(workspace: merged.0, credentials: merged.1, expectedWorkspace: original, expectedCredentials: originalCredentials) == nil, "unexpected cleanup warning")
        let reopened = try EncryptedStore(root: location)
        try require(try reopened.workspace() == merged.0 && reopened.credentials() == merged.1, "atomic data did not reopen")
        try require(try Data(contentsOf: trustPath) == trustBytes && Data(contentsOf: keyPath) == keyBytes, "trust or device key changed")
        try require(merged.0.snippets == original.snippets && merged.0.groups == original.groups, "unselected workspace data changed")
        try rejects { _ = try store.commitImport(workspace: merged.0, credentials: merged.1, expectedWorkspace: original, expectedCredentials: originalCredentials) }
        print("PASS atomic import, original IDs/fields/collections, trust/key preservation and stale preview")

        var changed = vector.payload
        changed.hosts[0].note = "different host metadata"
        changed.credentials[0].username = "different-login"
        changed.passwords["password-one"] = "different-secret"
        let skipped = try TransferImportPreview(payload: changed, workspace: merged.0, credentials: merged.1)
        try require(skipped.skippedHostCount == 1 && skipped.skippedCredentialCount == 1, "existing IDs not counted as skipped")
        try require(skipped.newHosts.isEmpty && skipped.newCredentials.isEmpty && skipped.localCredentialHosts.isEmpty, "skipped host triggered a write or local credential confirmation")
        let unchanged = skipped.merged()
        try require(unchanged.0 == merged.0 && unchanged.1 == merged.1, "skipped records or secrets changed")
        let workspacePath = location.appendingPathComponent("data/\(EncryptedStore.workspaceName)")
        let credentialsPath = location.appendingPathComponent("data/\(EncryptedStore.credentialsName)")
        let workspaceCiphertext = try Data(contentsOf: workspacePath)
        let credentialsCiphertext = try Data(contentsOf: credentialsPath)
        try require(try store.commitImport(workspace: unchanged.0, credentials: unchanged.1, expectedWorkspace: skipped.workspace, expectedCredentials: skipped.credentials) == nil, "skipped-only transfer did not complete")
        try require(try Data(contentsOf: workspacePath) == workspaceCiphertext && Data(contentsOf: credentialsPath) == credentialsCiphertext, "skipped-only transfer rewrote ciphertext")

        var localBinding = vector.payload.hosts[0]
        localBinding.id = "new-local-binding"
        localBinding.startupCommand = "printf '%s\\n' 'startup 原文'\r\npwd"
        var freshBinding = localBinding
        freshBinding.id = "new-transferred-binding"
        freshBinding.credentialId = "new-password"
        var freshCredential = vector.payload.credentials[0]
        freshCredential.id = "new-password"
        changed.hosts.append(contentsOf: [localBinding, freshBinding])
        changed.credentials.append(freshCredential)
        changed.passwords["new-password"] = "new-secret"
        let mixed = try TransferImportPreview(payload: changed, workspace: merged.0, credentials: merged.1)
        try require(mixed.newHosts == [localBinding, freshBinding] && mixed.newCredentials == [freshCredential], "mixed transfer planned wrong insertions")
        try require(mixed.localCredentialHosts == [localBinding], "new host using retained local credential was not distinguished from skipped hosts or inserted credentials")
        try require(mixed.skippedHostCount == 1 && mixed.skippedCredentialCount == 1, "mixed transfer counts incorrect")
        let mixedResult = mixed.merged()
        let mixedStore = try EncryptedStore(root: root())
        try mixedStore.save(merged.0)
        try mixedStore.save(merged.1)
        _ = try mixedStore.commitImport(workspace: mixedResult.0, credentials: mixedResult.1, expectedWorkspace: mixed.workspace, expectedCredentials: mixed.credentials)
        let persistedWorkspace = try mixedStore.workspace()
        let persistedCredentials = try mixedStore.credentials()
        try require(persistedWorkspace.hosts == merged.0.hosts + [localBinding, freshBinding], "mixed import lost original host or references")
        try require(persistedCredentials.credentials == merged.1.credentials + [freshCredential], "mixed import overwrote local credential metadata")
        try require(persistedCredentials.passwords == ["password-one": "test-only-password", "new-password": "new-secret"], "mixed import overwrote local secret or lost new secret")

        var malformed = changed
        malformed.hosts.append(changed.hosts[0])
        try rejects { _ = try TransferImportPreview(payload: malformed, workspace: merged.0, credentials: merged.1) }
        malformed = changed
        malformed.credentials.append(changed.credentials[0])
        try rejects { _ = try TransferImportPreview(payload: malformed, workspace: merged.0, credentials: merged.1) }
        malformed = changed
        malformed.passwords.removeValue(forKey: "password-one")
        try rejects { _ = try TransferImportPreview(payload: malformed, workspace: merged.0, credentials: merged.1) }
        malformed = changed
        malformed.hosts[1].id = "snippet"
        try rejects { _ = try TransferImportPreview(payload: malformed, workspace: merged.0, credentials: merged.1) }
        var orphan = merged.1
        orphan.passwords["new-password"] = "existing-orphan-secret"
        try rejects { _ = try TransferImportPreview(payload: changed, workspace: merged.0, credentials: orphan) }
        print("PASS existing IDs skip metadata and secrets, mixed import requires only retained credential references, malformed input rejected, and skipped-only ciphertext unchanged")

        let failureRoot = root()
        let failureStore = try EncryptedStore(root: failureRoot)
        try failureStore.save(original); try failureStore.save(originalCredentials)
        let originalCipher = try Data(contentsOf: failureRoot.appendingPathComponent("data/\(EncryptedStore.workspaceName)"))
        let blocker = failureRoot.appendingPathComponent(".import-staging")
        try Data("not a directory".utf8).write(to: blocker)
        try rejects { _ = try failureStore.commitImport(workspace: merged.0, credentials: merged.1, expectedWorkspace: original, expectedCredentials: originalCredentials) }
        try require(try Data(contentsOf: failureRoot.appendingPathComponent("data/\(EncryptedStore.workspaceName)")) == originalCipher, "failed import replaced ciphertext")
        try FileManager.default.removeItem(at: blocker)
        let cancelled = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try failureStore.commitImport(workspace: merged.0, credentials: merged.1, expectedWorkspace: original, expectedCredentials: originalCredentials)
        }
        do { _ = try await cancelled.value; throw StoreError.invalid("cancelled transaction committed") }
        catch is CancellationError {}
        try require(try failureStore.workspace() == original && failureStore.credentials() == originalCredentials, "cancellation changed store")
        try FileManager.default.removeItem(at: failureRoot.appendingPathComponent(".security/device.key"))
        try rejects { _ = try EncryptedStore(root: failureRoot) }
        try require(!FileManager.default.fileExists(atPath: failureRoot.appendingPathComponent(".security/device.key").path), "missing key replaced")
        print("PASS real path failure, cancellation and missing key preserve original data")

        let raceRoot = root()
        let raceStore = try EncryptedStore(root: raceRoot)
        try raceStore.save(original); try raceStore.save(originalCredentials)
        let results = RaceResults()
        let baseline = original
        let group = DispatchGroup()
        let gate = DispatchSemaphore(value: 0)
        var second = vector.payload
        second.hosts[0].id = "other-host"; second.hosts[0].credentialId = "other-password"
        second.credentials[0].id = "other-password"; second.passwords = ["other-password": "other-secret"]
        let alternatives = [merged, try TransferImportPreview(payload: second, workspace: original, credentials: originalCredentials).merged()]
        for (index, alternative) in alternatives.enumerated() {
            group.enter()
            DispatchQueue.global().async {
                gate.wait()
                do {
                    _ = try raceStore.commitImport(workspace: alternative.0, credentials: alternative.1, expectedWorkspace: baseline, expectedCredentials: originalCredentials)
                    results.add(index)
                } catch { results.failed() }
                group.leave()
            }
        }
        gate.signal(); gate.signal()
        await withCheckedContinuation { continuation in group.notify(queue: .global()) { continuation.resume() } }
        try require(results.winners.count == 1 && results.failures == 1, "racing imports both committed")
        let winner = alternatives[results.winners[0]]
        try require(try raceStore.workspace() == winner.0 && raceStore.credentials() == winner.1, "racing import produced mixed payloads")
        print("PASS competing real filesystem transactions serialize without mixed payloads")

        let cleanupRoot = root()
        let cleanupStore = try EncryptedStore(root: cleanupRoot)
        try cleanupStore.save(original); try cleanupStore.save(originalCredentials)
        let protectedName = "cleanup-fixture"
        let protectedFile = cleanupRoot.appendingPathComponent("data/\(protectedName)")
        try Data("retained fixture".utf8).write(to: protectedFile)
        guard chflags(protectedFile.path, UInt32(UF_IMMUTABLE)) == 0 else { throw error() }
        defer {
            chflags(cleanupRoot.appendingPathComponent("data/\(protectedName)").path, 0)
            chflags(cleanupRoot.appendingPathComponent(".import-staging/\(protectedName)").path, 0)
        }
        let cleanupWarning = try cleanupStore.commitImport(workspace: merged.0, credentials: merged.1, expectedWorkspace: original, expectedCredentials: originalCredentials)
        try require(cleanupWarning?.contains("导入成功") == true, "cleanup failure was not reported after committed import")
        try require(try cleanupStore.workspace() == merged.0 && cleanupStore.credentials() == merged.1, "cleanup failure rolled back or mixed committed data")
        print("PASS real immutable-file cleanup failure reports committed success with warning")

        try await loopback(vector: vector, handshake: handshake, store: store, expected: merged)
        try await loopback(vector: peerVector, handshake: peerHandshake, store: store, expected: merged)
        print("PASS v1/v2 real loopback TCP framing, encrypted payload and receipt after committed data")
        try await peerCancellationTest(offer: peerOffer)
        print("PASS peer transport cancelled before discovery never starts a connection")
        try require(TransferNetworkError(.dns(DNSServiceErrorType(kDNSServiceErr_PolicyDenied))) == .localNetworkDenied, "Bonjour policy denial was left waiting")
        try require(TransferNetworkError(.posix(.ENETDOWN), reason: .localNetworkDenied) == .localNetworkDenied, "explicit local-network path denial was left waiting")
        try require(TransferNetworkError(.dns(DNSServiceErrorType(kDNSServiceErr_NoAuth))) == .bonjourAuthorizationFailed, "NoAuth was mislabeled as user permission denial or lost its recovery action")
        for error: NWError in [.dns(DNSServiceErrorType(kDNSServiceErr_NoSuchName)), .dns(DNSServiceErrorType(kDNSServiceErr_Timeout)), .posix(.ENETDOWN), .posix(.EACCES), .posix(.ECONNREFUSED)] {
            try require(TransferNetworkError(error) == nil, "ordinary network failure was mislabeled as permission denial")
        }
        for reason: NWPath.UnsatisfiedReason in [.notAvailable, .wifiDenied, .cellularDenied] {
            try require(TransferNetworkError(.posix(.ENETDOWN), reason: reason) == nil, "recoverable network wait was mislabeled as local-network permission denial")
        }
        print("PASS Bonjour NoAuth remains distinct from policy/path denial and other waiting states")
        try bonjourDeclarationTests(parent: parent)
        print("PASS actual Bundle metadata rejects missing, malformed and mismatched Bonjour declarations before discovery")
        try await networkFailureTests()
        print("PASS real TCP oversized frame rejection and cancelled receive closes peer")
    }

    static func bonjourDeclarationTests(parent: URL) throws {
        func bundle(services: Any?, usage: Any?) throws -> Bundle {
            let location = parent.appendingPathComponent(UUID().uuidString).appendingPathExtension("bundle")
            let contents = location.appendingPathComponent("Contents")
            try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
            var info: [String: Any] = ["CFBundleIdentifier": "vip.kodify.termfaro.tests.\(UUID().uuidString)", "CFBundlePackageType": "BNDL"]
            info["NSBonjourServices"] = services
            info["NSLocalNetworkUsageDescription"] = usage
            let bytes = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            try bytes.write(to: contents.appendingPathComponent("Info.plist"))
            guard let result = Bundle(url: location) else { throw StoreError.invalid("test bundle did not load") }
            return result
        }
        try TransferTCP.validateBonjourDeclaration(bundle(services: ["_other._tcp", "_termfaro._tcp"], usage: "Nearby encrypted transfer"))
        for services: Any? in [nil, "_termfaro._tcp", ["_other._tcp"], ["_termfaro._tcp."]] {
            do {
                try TransferTCP.validateBonjourDeclaration(bundle(services: services, usage: "Nearby encrypted transfer"))
                throw StoreError.invalid("missing or malformed service declaration passed")
            } catch TransferNetworkError.invalidBonjourDeclaration(let detail) {
                try require(detail.contains("NSBonjourServices"), "service declaration failure lost its installation-specific diagnosis")
            }
        }
        for usage: Any? in [nil, "", " \n", 42] {
            do {
                try TransferTCP.validateBonjourDeclaration(bundle(services: ["_termfaro._tcp"], usage: usage))
                throw StoreError.invalid("missing or malformed local-network purpose passed")
            } catch TransferNetworkError.invalidBonjourDeclaration(let detail) {
                try require(detail.contains("NSLocalNetworkUsageDescription"), "local-network declaration failure lost its installation-specific diagnosis")
            }
        }
    }

    static func checkVector(_ vector: Vector, expectedVersion: Int) throws -> (TransferOffer, TransferHandshake) {
        let offer = try TransferOffer(vector.qr)
        try require(offer.version == expectedVersion, "offer version mismatch")
        let phoneKey = try P256.KeyAgreement.PrivateKey(rawRepresentation: transferHexDecode(vector.clientPrivateKeyHex))
        let handshake = try TransferHandshake(offer: offer, privateKey: phoneKey)
        try require(handshake.base == transferHexDecode(vector.baseHex), "transcript mismatch")
        try require(handshake.key.withUnsafeBytes { Data($0) } == transferHexDecode(vector.keyHex), "HKDF mismatch")
        try require(handshake.confirmationCode(transferHexDecode(vector.confirmationFrameHex)) == vector.code, "SAS mismatch")
        try require(handshake.open(transferHexDecode(vector.confirmationFrameHex), kind: "confirm") == Data(vector.confirmationPlaintext.utf8), "confirmation mismatch")
        let desktop = try P256.KeyAgreement.PrivateKey(rawRepresentation: transferHexDecode(vector.serverPrivateKeyHex))
        let shared = try desktop.sharedSecretFromKeyAgreement(with: phoneKey.publicKey)
        try require(shared.withUnsafeBytes { Data($0) } == transferHexDecode(vector.sharedSecretHex), "ECDH mismatch")
        try require(transferBase64Encode(desktop.publicKey.x963Representation) == vector.serverPublicKey, "desktop public key mismatch")
        let hello = try JSONSerialization.jsonObject(with: handshake.hello) as! [String: Any]
        try require(hello["version"] as? Int == expectedVersion && hello["sessionId"] as? String == vector.sessionId && hello["publicKey"] as? String == vector.clientPublicKey, "hello fields changed")
        try require(handshake.seal(Data(), kind: "hello", nonce: AES.GCM.Nonce(data: Data(0..<12))) == transferHexDecode(vector.helloProofHex), "hello proof mismatch")
        let payloadBytes = try handshake.open(transferHexDecode(vector.payloadFrameHex), kind: "payload")
        try require(payloadBytes == Data(vector.plaintext.utf8), "payload decrypt mismatch")
        try require(handshake.seal(payloadBytes, kind: "payload", nonce: AES.GCM.Nonce(data: Data(12..<24))) == transferHexDecode(vector.payloadFrameHex), "payload encrypt mismatch")
        try require(handshake.seal(Data(vector.receiptPlaintext.utf8), kind: "receipt", nonce: AES.GCM.Nonce(data: Data(24..<36))) == transferHexDecode(vector.receiptFrameHex), "receipt mismatch")
        try vector.payload.validate()
        var tampered = try transferHexDecode(vector.payloadFrameHex); tampered[tampered.count - 1] ^= 1
        try rejects { _ = try handshake.open(tampered, kind: "payload") }
        try rejects { _ = try handshake.open(transferHexDecode(vector.helloProofHex), kind: "receipt") }
        try rejects { _ = try handshake.confirmationCode(handshake.seal(Data(#"{"challenge":"AA"}"#.utf8), kind: "confirm")) }
        try rejects { _ = try handshake.confirmationCode(transferHexDecode(vector.payloadFrameHex)) }
        return (offer, handshake)
    }

    static func loopback(vector: Vector, handshake: TransferHandshake, store: EncryptedStore, expected: (Workspace, CredentialStore)) async throws {
        let server = try LoopbackServer()
        defer { server.close() }
        let serverWork = Task.detached {
            let descriptor = try server.accept()
            defer { Darwin.close(descriptor) }
            let hello = try JSONSerialization.jsonObject(with: server.frame(descriptor, maximum: 4096)) as! [String: Any]
            try require(hello["publicKey"] as? String == vector.clientPublicKey, "wire hello mismatch")
            try require(try handshake.open(server.frame(descriptor, maximum: 4096), kind: "hello").isEmpty, "wire proof mismatch")
            try server.send(descriptor, bytes: transferHexDecode(vector.confirmationFrameHex))
            try server.send(descriptor, bytes: transferHexDecode(vector.payloadFrameHex))
            let receipt = try handshake.open(server.frame(descriptor, maximum: 4096), kind: "receipt")
            try require(receipt == Data(vector.receiptPlaintext.utf8), "wire receipt mismatch")
            try require(try store.workspace() == expected.0 && store.credentials() == expected.1, "receipt preceded local commit")
        }
        let connection = TransferTCP(address: "127.0.0.1", port: server.port)
        defer { connection.cancel() }
        try await connection.connect()
        try await connection.sendFrame(handshake.hello)
        try await connection.sendFrame(handshake.seal(Data(), kind: "hello"))
        let confirmation = try await connection.receiveFrame(maximum: 4096)
        try require(try handshake.confirmationCode(confirmation) == vector.code, "wire confirmation code mismatch")
        let payload = try await connection.receiveFrame(maximum: TransferHandshake.maximumFrame)
        try require(try handshake.open(payload, kind: "payload") == Data(vector.plaintext.utf8), "wire payload mismatch")
        try await connection.sendFrame(handshake.seal(Data(vector.receiptPlaintext.utf8), kind: "receipt"))
        try await serverWork.value
    }

    static func peerSmoke(qr: String, vector: Vector) async throws {
        let offer = try TransferOffer(qr)
        try require(offer.version == 2, "peer smoke requires explicit applePeer offer")
        let key = try P256.KeyAgreement.PrivateKey(rawRepresentation: transferHexDecode(vector.clientPrivateKeyHex))
        let handshake = try TransferHandshake(offer: offer, privateKey: key)
        let connection = TransferTCP(offer: offer)
        defer { connection.cancel() }
        try await withThrowingTaskGroup(of: Void.self) { group in
            group.addTask {
                try await connection.connect()
                try await connection.sendFrame(handshake.hello)
                try await connection.sendFrame(handshake.seal(Data(), kind: "hello"))
                let confirmation = try await connection.receiveFrame(maximum: 4096)
                let code = try handshake.confirmationCode(confirmation)
                try require(code.count == 6 && code.allSatisfy(\.isNumber), "peer confirmation was not authenticated")
                let frame = try await connection.receiveFrame(maximum: TransferHandshake.maximumFrame)
                let plaintext = try handshake.open(frame, kind: "payload")
                try require(plaintext == Data(vector.plaintext.utf8), "peer payload differs from selected fixture")
                let payload = try JSONDecoder().decode(TransferPayload.self, from: plaintext)
                let directory = FileManager.default.temporaryDirectory.appendingPathComponent("termfaro-peer-smoke-\(UUID().uuidString)")
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
                defer { try! FileManager.default.removeItem(at: directory) }
                let store = try EncryptedStore(root: directory)
                let original = Workspace(); let credentials = CredentialStore()
                try store.save(original); try store.save(credentials)
                let preview = try TransferImportPreview(payload: payload, workspace: original, credentials: credentials)
                let merged = preview.merged()
                _ = try store.commitImport(workspace: merged.0, credentials: merged.1, expectedWorkspace: original, expectedCredentials: credentials)
                try require(try store.workspace() == merged.0 && store.credentials() == merged.1, "peer receipt preceded committed import")
                try await connection.sendFrame(handshake.seal(Data(vector.receiptPlaintext.utf8), kind: "receipt"))
            }
            group.addTask {
                try await Task.sleep(nanoseconds: 30_000_000_000)
                throw StoreError.invalid("peer Bonjour transfer timed out; Wi-Fi/local-network permission is required")
            }
            defer { group.cancelAll() }
            _ = try await group.next()
        }
    }

    static func peerCancellationTest(offer: TransferOffer) async throws {
        let cancelled = TransferTCP(offer: offer)
        cancelled.cancel()
        do { try await cancelled.connect(); throw StoreError.invalid("cancelled peer discovery connected") }
        catch is CancellationError {}
        do { try await cancelled.sendFrame(Data()); throw StoreError.invalid("cancelled peer transport sent a frame") }
        catch is CancellationError {}
        do { _ = try await cancelled.receiveFrame(maximum: 4096); throw StoreError.invalid("cancelled peer transport received a frame") }
        catch is CancellationError {}
    }

    static func networkFailureTests() async throws {
        let oversized = try LoopbackServer()
        defer { oversized.close() }
        let oversizedWork = Task.detached {
            let descriptor = try oversized.accept(); defer { Darwin.close(descriptor) }
            try oversized.raw(descriptor, bytes: Data([1, 0, 0, 1]))
        }
        let receiver = TransferTCP(address: "127.0.0.1", port: oversized.port)
        defer { receiver.cancel() }
        try await receiver.connect()
        var rejectedSize = false
        do { _ = try await receiver.receiveFrame(maximum: TransferHandshake.maximumFrame) }
        catch let error as StoreError { rejectedSize = error.localizedDescription.contains("大小") }
        try require(rejectedSize, "oversized frame was not rejected at its header")
        try await oversizedWork.value

        let idle = try LoopbackServer()
        defer { idle.close() }
        let idleWork = Task.detached {
            let descriptor = try idle.accept(); defer { Darwin.close(descriptor) }
            var byte: UInt8 = 0
            try require(recv(descriptor, &byte, 1, 0) == 0, "cancel did not close peer")
        }
        let waiting = TransferTCP(address: "127.0.0.1", port: idle.port)
        defer { waiting.cancel() }
        try await waiting.connect()
        let pending = Task { try await waiting.receiveFrame(maximum: TransferHandshake.maximumFrame) }
        try await Task.sleep(nanoseconds: 10_000_000)
        pending.cancel()
        var cancelled = false
        do { _ = try await pending.value } catch { cancelled = true }
        try require(cancelled, "cancelled receive returned payload")
        try await idleWork.value
    }

    static func require(_ condition: @autoclosure () throws -> Bool, _ message: String) throws {
        if try !condition() { throw StoreError.invalid(message) }
    }
    static func rejects(_ body: () throws -> Void) throws {
        do { try body() } catch { return }; throw StoreError.invalid("Expected failure")
    }
}

private final class RaceResults: @unchecked Sendable {
    private let lock = NSLock()
    private(set) var winners: [Int] = []
    private(set) var failures = 0
    func add(_ value: Int) { lock.lock(); winners.append(value); lock.unlock() }
    func failed() { lock.lock(); failures += 1; lock.unlock() }
}

private final class LoopbackServer: @unchecked Sendable {
    private let descriptor: Int32
    let port: UInt16
    init() throws {
        let socketDescriptor = socket(AF_INET, SOCK_STREAM, 0)
        descriptor = socketDescriptor
        guard socketDescriptor >= 0 else { throw error() }
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size); address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(socketDescriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
        guard bound == 0, listen(socketDescriptor, 1) == 0 else { Darwin.close(socketDescriptor); throw error() }
        var size = socklen_t(MemoryLayout<sockaddr_in>.size)
        guard withUnsafeMutablePointer(to: &address, { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(socketDescriptor, $0, &size) } }) == 0 else { Darwin.close(socketDescriptor); throw error() }
        port = UInt16(bigEndian: address.sin_port)
    }
    func accept() throws -> Int32 {
        let client = Darwin.accept(descriptor, nil, nil)
        guard client >= 0 else { throw error() }
        var timeout = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var enabled: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &enabled, socklen_t(MemoryLayout<Int32>.size))
        return client
    }
    func frame(_ client: Int32, maximum: Int) throws -> Data {
        let header = try read(client, count: 4)
        let count = header.reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
        guard count <= maximum else { throw StoreError.invalid("test frame bound") }
        return try read(client, count: Int(count))
    }
    func send(_ client: Int32, bytes: Data) throws {
        let size = UInt32(bytes.count)
        let framed = Data([UInt8(size >> 24), UInt8((size >> 16) & 255), UInt8((size >> 8) & 255), UInt8(size & 255)]) + bytes
        try raw(client, bytes: framed)
    }
    func raw(_ client: Int32, bytes: Data) throws {
        try bytes.withUnsafeBytes { raw in
            var offset = 0
            while offset < raw.count {
                let count = Darwin.send(client, raw.baseAddress!.advanced(by: offset), min(3, raw.count - offset), 0)
                guard count > 0 else { throw error() }; offset += count
            }
        }
    }
    private func read(_ client: Int32, count: Int) throws -> Data {
        var result = Data(count: count)
        try result.withUnsafeMutableBytes { raw in
            var offset = 0
            while offset < raw.count {
                let size = recv(client, raw.baseAddress!.advanced(by: offset), raw.count - offset, 0)
                guard size > 0 else { throw StoreError.invalid("loopback read failed: \(errno)") }; offset += size
            }
        }
        return result
    }
    func close() { shutdown(descriptor, SHUT_RDWR); Darwin.close(descriptor) }
}

private func error() -> Error { NSError(domain: NSPOSIXErrorDomain, code: Int(errno)) }
