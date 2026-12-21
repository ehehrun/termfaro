import Foundation
import Combine
import Darwin

private struct SmokeFailure: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

@main
struct SSHSmoke {
    @MainActor
    static func main() async {
        do { try await run(); print("Swift SSH smoke passed: imported credential IDs/secrets after cold reopen, trust, encrypted key, multi-round OTP, raw PTY, resize, SFTP, conflicts, cancellation.") }
        catch { fputs("SSH smoke failed: \(error.localizedDescription)\n", stderr); exit(1) }
    }

    @MainActor
    private static func wait(_ label: String, until condition: () throws -> Bool) async throws {
        for _ in 0..<750 {
            if try condition() { return }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        throw SmokeFailure("Timed out: \(label)")
    }

    @MainActor
    private static func run() async throws {
        guard CommandLine.arguments.count == 3, let port = Int(CommandLine.arguments[1]) else { throw SmokeFailure("Expected port and fixture directory.") }
        let directory = URL(fileURLWithPath: CommandLine.arguments[2])
        let sourceKey = try String(contentsOf: directory.appendingPathComponent("user-key"), encoding: .utf8)
        var host = Host.new()
        host.name = "Loopback"; host.hostname = "127.0.0.1"; host.port = port; host.username = "keyotp"
        let sourceCredential = Credential(kind: .sshKey, id: "fixture", name: "Fixture", username: "unchanged-reference", identityFile: "", storedPrivateKey: true)
        let sourceLogin = Credential(kind: .password, id: "password", name: "Password", username: "otp")
        host.credentialId = sourceCredential.id
        var passwordHost = Host.new()
        passwordHost.name = "Password loopback"; passwordHost.hostname = "127.0.0.1"; passwordHost.port = port
        passwordHost.username = "host-username-is-not-the-password-login"; passwordHost.credentialId = sourceLogin.id
        var phoneWorkspace = Workspace(); phoneWorkspace.hosts = [host, passwordHost]
        let importRoot = directory.appendingPathComponent("imported-store")
        let beforeImport = try EncryptedStore(root: importRoot)
        try beforeImport.save(phoneWorkspace); try beforeImport.save(CredentialStore())
        var incomingHosts = phoneWorkspace.hosts
        incomingHosts[0].name = "Desktop name must not overwrite phone host"
        let payload = TransferPayload(version: 1, hosts: incomingHosts, credentials: [sourceCredential, sourceLogin],
                                      passwords: [sourceLogin.id: "saved-password"], privateKeys: [sourceCredential.id: sourceKey])
        let preview = try TransferImportPreview(payload: payload, workspace: beforeImport.workspace(), credentials: beforeImport.credentials())
        guard preview.newHosts.isEmpty, preview.skippedHostCount == 2, preview.newCredentials.count == 2 else {
            throw SmokeFailure("Existing host IDs prevented importing their missing credential IDs.")
        }
        let merged = preview.merged()
        _ = try beforeImport.commitImport(workspace: merged.0, credentials: merged.1,
                                          expectedWorkspace: preview.workspace, expectedCredentials: preview.credentials)
        let reopened = try EncryptedStore(root: importRoot)
        let reopenedWorkspace = try reopened.workspace()
        let reopenedCredentials = try reopened.credentials()
        guard reopenedWorkspace == phoneWorkspace,
              let credential = reopenedCredentials.credentials.first(where: { $0.id == reopenedWorkspace.hosts[0].credentialId }),
              let login = reopenedCredentials.credentials.first(where: { $0.id == reopenedWorkspace.hosts[1].credentialId }),
              credential == sourceCredential, login == sourceLogin,
              let key = reopenedCredentials.privateKeys[credential.id], key == sourceKey,
              let password = reopenedCredentials.passwords[login.id], password == "saved-password" else {
            throw SmokeFailure("Cold reopen lost original host bindings, credential metadata or transferred secrets.")
        }
        host = reopenedWorkspace.hosts[0]
        let client = SSHClient()
        var trusted: [KnownHost] = []
        var received = Data()
        var rounds = 0
        var keyPrompts = 0
        var pauseOutput = false
        var paused = false
        var backpressureCPU: Double = 0
        client.onOutput = {
            if pauseOutput && !paused {
                paused = true
                let started = clock()
                usleep(300_000)
                backpressureCPU = Double(clock() - started) / Double(CLOCKS_PER_SEC)
            }
            received.append($0)
        }
        client.onTrust = { trusted.append($0) }
        let subscription = client.$challenge.sink { challenge in
            guard let challenge else { return }
            switch challenge.kind {
            case .hostTrust:
                precondition(challenge.fingerprint?.hasPrefix("SHA256:") == true)
                client.answer(challengeID: challenge.id, responses: [], trust: true)
            case .keyPassphrase:
                keyPrompts += 1
                client.answer(challengeID: challenge.id, responses: ["fixture-passphrase"])
            case .keyboardInteractive:
                rounds += 1
                let values = challenge.prompts.map { prompt -> String in
                    switch prompt.text {
                    case "OTP 1:": precondition(!prompt.echo); return "123456"
                    case "OTP 2:": precondition(!prompt.echo); return "654321"
                    case "Label:": precondition(prompt.echo); return "device"
                    default: preconditionFailure("Unexpected prompt: \(prompt.text)")
                    }
                }
                client.answer(challengeID: challenge.id, responses: values)
            case .password: preconditionFailure("Unexpected password fallback")
            }
        }
        defer { subscription.cancel(); client.disconnect() }
        client.resize(cols: 113, rows: 37)
        client.connect(host: host, credential: credential, password: nil, privateKey: key, knownHosts: [])
        try await wait("key + OTP connect") {
            if client.state == "failed" { throw SmokeFailure(client.error ?? "Connection failed") }
            return client.state == "connected"
        }
        guard trusted.count == 1, rounds == 2, keyPrompts == 1 else { throw SmokeFailure("Trust/key/OTP rounds were lost.") }
        let raw = Data([0x41, 0, 0xff, 0x42, 0x0d])
        client.input(raw)
        try await wait("raw PTY and initial resize") {
            received.range(of: raw) != nil && received.range(of: Data("SIZE:113x37".utf8)) != nil
        }
        pauseOutput = true
        client.input(Data("BURST".utf8))
        try await wait("bounded output backpressure") { received.range(of: Data("BURST-DONE".utf8)) != nil }
        guard paused, backpressureCPU < 0.22 else { throw SmokeFailure("Output backpressure spun the worker CPU (\(backpressureCPU)s during 0.3s pause).") }
        let listing = try await client.list(path: "/")
        guard listing.contains(where: { $0.name == "seed.txt" && !$0.isDirectory }),
              listing.contains(where: { $0.name == "folder" && $0.isDirectory }) else { throw SmokeFailure("SFTP entry metadata was lost.") }
        let source = directory.appendingPathComponent("source.bin")
        let contents = Data((0..<196_611).map { UInt8($0 % 251) })
        try contents.write(to: source)
        try await client.upload(from: source, to: "/roundtrip.bin")
        let target = directory.appendingPathComponent("download.bin")
        try await client.download(path: "/roundtrip.bin", to: target)
        guard try Data(contentsOf: target) == contents else { throw SmokeFailure("SFTP changed file bytes.") }
        do { try await client.upload(from: source, to: "/seed.txt"); throw SmokeFailure("Upload replaced an existing file.") }
        catch is SmokeFailure { throw SmokeFailure("Upload conflict was not rejected.") }
        catch {}
        let seedTarget = directory.appendingPathComponent("seed-download.txt")
        try await client.download(path: "/seed.txt", to: seedTarget)
        guard try Data(contentsOf: seedTarget) == Data("original-seed".utf8) else { throw SmokeFailure("Remote conflict damaged the target.") }
        do { try await client.download(path: "/seed.txt", to: target); throw SmokeFailure("Download replaced an existing file.") }
        catch is SmokeFailure { throw SmokeFailure("Download conflict was not rejected.") }
        catch {}
        guard try Data(contentsOf: target) == contents else { throw SmokeFailure("Local conflict damaged the target.") }
        guard try FileManager.default.contentsOfDirectory(atPath: directory.path).allSatisfy({ !$0.hasSuffix(".part") }) else { throw SmokeFailure("Download leaked a temporary file.") }
        guard try await client.list(path: "/").allSatisfy({ !$0.name.hasSuffix(".part") }) else { throw SmokeFailure("Upload leaked a temporary file.") }
        client.disconnect()
        subscription.cancel()
        func authRequests() throws -> Int {
            let stats = try JSONSerialization.jsonObject(with: Data(contentsOf: directory.appendingPathComponent("stats.json"))) as! [String: Any]
            return stats["authRequests"] as! Int
        }
        let authBeforeTrustFailures = try authRequests()

        let foreignKey = directory.appendingPathComponent("foreign-identity-reference")
        try Data("not-readable-source-secret".utf8).write(to: foreignKey)
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: foreignKey.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: foreignKey.path) }
        host.identityFile = foreignKey.path; host.credentialId = nil
        client.connect(host: host, credential: nil, password: nil, privateKey: nil, knownHosts: trusted)
        try await wait("foreign host identityFile rejection") { client.state == "failed" }
        guard client.error?.contains("identityFile 是源设备") == true else { throw SmokeFailure("Foreign host path was read instead of rejecting its reference.") }
        client.disconnect(); host.identityFile = ""
        let fileReference = Credential(kind: .sshKey, id: "foreign", name: "Foreign reference", username: "", identityFile: foreignKey.path, storedPrivateKey: false)
        client.connect(host: host, credential: fileReference, password: nil, privateKey: nil, knownHosts: trusted)
        try await wait("foreign credential identityFile rejection") { client.state == "failed" }
        guard client.error?.contains("identityFile 是源设备") == true, try authRequests() == authBeforeTrustFailures else {
            throw SmokeFailure("Foreign credential path was read or sent authentication.")
        }
        client.disconnect(); host.credentialId = credential.id

        // A saved raw key must connect without asking for trust again; a changed
        // key and a failed trust-store commit must stop before any credentials.
        var denied = trusted[0]
        denied.key = Data("changed".utf8).base64EncodedString()
        client.connect(host: host, credential: credential, password: nil, privateKey: key, knownHosts: [denied])
        try await wait("changed-key rejection") { client.state == "failed" }
        guard client.error?.contains("has changed") == true else { throw SmokeFailure("Changed host key was not rejected.") }
        client.disconnect()
        client.onTrust = { _ in throw SmokeFailure("fixture trust persistence denied") }
        let acceptOnly = client.$challenge.sink { challenge in
            if let challenge, challenge.kind == .hostTrust { client.answer(challengeID: challenge.id, responses: [], trust: true) }
        }
        client.connect(host: host, credential: credential, password: nil, privateKey: key, knownHosts: [])
        try await wait("failed trust persistence") { client.state == "failed" }
        guard client.error?.contains("fixture trust persistence denied") == true else { throw SmokeFailure("Trust persistence error was swallowed.") }
        acceptOnly.cancel(); client.disconnect()
        guard try authRequests() == authBeforeTrustFailures else { throw SmokeFailure("Credentials were sent before trust was validated and saved.") }
        host.proxyJump = "unsupported@jump"
        client.connect(host: host, credential: credential, password: nil, privateKey: key, knownHosts: trusted)
        try await wait("ProxyJump rejected before direct connect") { client.state == "failed" }
        guard client.error?.contains("ProxyJump") == true, try authRequests() == authBeforeTrustFailures else { throw SmokeFailure("Unsupported ProxyJump connected directly.") }
        client.disconnect(); host.proxyJump = ""

        host = reopenedWorkspace.hosts[1]
        var otpPrompts = 0
        let otp = client.$challenge.sink { challenge in
            guard let challenge else { return }
            precondition(challenge.kind == .keyboardInteractive)
            precondition(challenge.prompts.map(\.text) == ["OTP 1:"])
            otpPrompts += 1
            client.answer(challengeID: challenge.id, responses: ["123456"])
        }
        client.connect(host: host, credential: login, password: password, privateKey: nil, knownHosts: trusted)
        try await wait("saved password + OTP") {
            if client.state == "failed" { throw SmokeFailure(client.error ?? "OTP failed") }
            return client.state == "connected"
        }
        guard otpPrompts == 1 else { throw SmokeFailure("Saved password was not used exactly once.") }
        otp.cancel(); client.disconnect()

        host.username = "cancel"; host.credentialId = nil
        client.connect(host: host, credential: nil, password: nil, privateKey: nil, knownHosts: trusted)
        try await wait("pending challenge") { client.challenge != nil }
        client.disconnect()
        try await wait("all sockets closed") {
            let stats = try JSONSerialization.jsonObject(with: Data(contentsOf: directory.appendingPathComponent("stats.json"))) as! [String: Any]
            return stats["active"] as? Int == 0
        }
        let stats = try JSONSerialization.jsonObject(with: Data(contentsOf: directory.appendingPathComponent("stats.json"))) as! [String: Any]
        guard stats["authenticated"] as? Int == 2 else { throw SmokeFailure("Unexpected successful authentication.") }
    }
}
