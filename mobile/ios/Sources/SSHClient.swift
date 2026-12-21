import Foundation
import Combine
import CryptoKit
import Darwin
import CSSH2

struct AuthenticationPrompt: Identifiable, Sendable {
    let id: Int
    let text: String
    let echo: Bool
}

struct AuthenticationChallenge: Identifiable, Sendable {
    enum Kind: String, Sendable { case hostTrust, password, keyPassphrase, keyboardInteractive }
    let id: UUID
    let kind: Kind
    let name: String
    let instruction: String
    let prompts: [AuthenticationPrompt]
    let fingerprint: String?
}

struct RemoteFileEntry: Identifiable, Sendable {
    let name: String
    let path: String
    let isDirectory: Bool
    let isSymlink: Bool
    let size: UInt64
    let modifiedAt: UInt64?
    var id: String { path }
}

private struct SSHFailure: LocalizedError, Sendable {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

private struct SSHRemoteExit: Error { let status: Int32 }

@MainActor
final class SSHClient: ObservableObject {
    @Published private(set) var state = "idle"
    @Published private(set) var challenge: AuthenticationChallenge?
    @Published private(set) var error: String?
    var onOutput: ((Data) -> Void)?
    var onTrust: ((KnownHost) async throws -> Void)?
    private var worker: SSHWorker?
    private var lastSize = (80, 24)

    func connect(host: Host, credential: Credential?, password: String?, privateKey: String?, knownHosts: [KnownHost]) {
        disconnect()
        error = nil
        state = "connecting"
        let next = SSHWorker(host: host, credential: credential, password: password,
                             privateKey: privateKey, knownHosts: knownHosts) { [weak self] source, event in
            Task { @MainActor [weak self] in
                guard let self, self.worker === source else {
                    if case .output(let bytes) = event { source.acknowledgeOutput(bytes.count) }
                    return
                }
                switch event {
                case .state(let value): self.state = value
                case .error(let value): self.error = value
                case .challenge(let value): self.challenge = value
                case .clearChallenge(let id):
                    if self.challenge?.id == id { self.challenge = nil }
                case .output(let bytes):
                    self.onOutput?(bytes)
                    source.acknowledgeOutput(bytes.count)
                case .persistTrust(let record, let id):
                    do {
                        guard let save = self.onTrust else { throw SSHFailure("Host trust storage is unavailable.") }
                        try await save(record)
                        source.completeTrust(id: id, result: .success(()))
                    } catch { source.completeTrust(id: id, result: .failure(error)) }
                }
            }
        }
        worker = next
        next.enqueueResize(cols: lastSize.0, rows: lastSize.1)
        next.start()
    }

    func input(_ data: Data) { worker?.enqueueInput(data) }
    func resize(cols: Int, rows: Int) {
        guard cols > 0, rows > 0, cols <= 65_535, rows <= 65_535 else { return }
        lastSize = (cols, rows)
        worker?.enqueueResize(cols: cols, rows: rows)
    }

    func answer(challengeID: UUID, responses: [String], trust: Bool = false) {
        worker?.answer(id: challengeID, responses: responses, trust: trust)
    }

    func disconnect() {
        worker?.cancel()
        worker = nil
        challenge = nil
        state = "closed"
    }

    func list(path: String) async throws -> [RemoteFileEntry] {
        guard let worker, state == "connected" else { throw SSHFailure("SSH is not connected.") }
        return try await worker.submit { try $0.list(path: path) }
    }

    func download(path: String, to destination: URL) async throws {
        guard let worker, state == "connected" else { throw SSHFailure("SSH is not connected.") }
        try await worker.submit { try $0.download(path: path, to: destination) }
    }

    func upload(from source: URL, to path: String) async throws {
        guard let worker, state == "connected" else { throw SSHFailure("SSH is not connected.") }
        try await worker.submit { try $0.upload(from: source, to: path) }
    }

    deinit { worker?.cancel() }
}

// Every libssh2 handle and the socket belong to this one worker thread. Only its
// small command/authentication mailbox is shared with the UI.
private final class SSHWorker: @unchecked Sendable {
    private static let initialization = libssh2_init(0)
    enum Event {
        case state(String), error(String), challenge(AuthenticationChallenge?), output(Data)
        case clearChallenge(UUID)
        case persistTrust(KnownHost, UUID)
    }
    private struct Answer { let responses: [String]; let trust: Bool }
    private struct Operation {
        let run: (SSHWorker) -> Void
        let reject: (Error) -> Void
    }
    private let host: Host
    private let credential: Credential?
    private var password: String?
    private var privateKey: String?
    private let knownHosts: [KnownHost]
    private let emit: (SSHWorker, Event) -> Void
    private let mailbox = NSCondition()
    private var cancelled = false
    private var acceptingOperations = true
    private var incoming: [Data] = []
    private var inputBytes = 0
    private var outputBytes = 0
    private var requestedSize: (Int, Int)?
    private var operations: [Operation] = []
    private var awaitingID: UUID?
    private var answerResult: Result<Answer, Error>?
    private var socketFD: Int32 = -1
    private var session: OpaquePointer?
    private var terminal: OpaquePointer?
    private var sftp: OpaquePointer?
    private var remoteHandles = Set<OpaquePointer>()
    private var terminalReady = false
    private var pendingInput: [Data] = []
    private var inputOffset = 0
    private var sizeInProgress: (Int, Int)?
    private var callbackError: Error?
    private var userWait: TimeInterval = 0
    private var usedSavedPassword = false
    private var username = ""

    init(host: Host, credential: Credential?, password: String?, privateKey: String?,
         knownHosts: [KnownHost], emit: @escaping (SSHWorker, Event) -> Void) {
        self.host = host; self.credential = credential; self.password = password
        self.privateKey = privateKey; self.knownHosts = knownHosts; self.emit = emit
    }

    func start() { Thread { self.run() }.start() }

    func cancel() {
        mailbox.lock(); cancelled = true; mailbox.broadcast(); mailbox.unlock()
    }

    private func checkCancellation() throws {
        mailbox.lock(); let stopped = cancelled; mailbox.unlock()
        if stopped { throw CancellationError() }
    }

    func enqueueInput(_ data: Data) {
        guard !data.isEmpty else { return }
        mailbox.lock()
        let accepted = acceptingOperations && !cancelled && inputBytes + data.count <= 1_048_576
        if accepted { incoming.append(data); inputBytes += data.count; mailbox.broadcast() }
        mailbox.unlock()
        if !accepted { emit(self, .error("Terminal input is full or the session is closed; input was not sent.")) }
    }

    func enqueueResize(cols: Int, rows: Int) {
        guard cols > 0, rows > 0, cols <= 65_535, rows <= 65_535 else { return }
        mailbox.lock(); requestedSize = (cols, rows); mailbox.broadcast(); mailbox.unlock()
    }

    func acknowledgeOutput(_ count: Int) {
        mailbox.lock(); outputBytes -= count; mailbox.broadcast(); mailbox.unlock()
    }

    func answer(id: UUID, responses: [String], trust: Bool) {
        mailbox.lock()
        if awaitingID == id, answerResult == nil {
            answerResult = .success(Answer(responses: responses, trust: trust)); mailbox.broadcast()
        }
        mailbox.unlock()
    }

    func completeTrust(id: UUID, result: Result<Void, Error>) {
        mailbox.lock()
        if awaitingID == id, answerResult == nil {
            answerResult = result.map { Answer(responses: [], trust: true) }; mailbox.broadcast()
        }
        mailbox.unlock()
    }

    func submit<T>(_ action: @escaping (SSHWorker) throws -> T) async throws -> T {
        try Task.checkCancellation()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let operation = Operation(run: { owner in
                    do { continuation.resume(returning: try action(owner)) }
                    catch { continuation.resume(throwing: error) }
                }, reject: { continuation.resume(throwing: $0) })
                mailbox.lock()
                let accepted = acceptingOperations && !cancelled
                if accepted { operations.append(operation); mailbox.broadcast() }
                mailbox.unlock()
                if !accepted { operation.reject(CancellationError()) }
            }
        } onCancel: { self.cancel() }
    }

    private func run() {
        defer {
            mailbox.lock(); acceptingOperations = false; cancelled = true; let remaining = operations
            operations.removeAll(); incoming.removeAll(); mailbox.broadcast(); mailbox.unlock()
            password = nil; privateKey = nil; pendingInput.removeAll()
            remaining.forEach { $0.reject(CancellationError()) }
            cleanup()
            emit(self, .challenge(nil))
        }
        do {
            guard host.proxyJump.isEmpty else { throw SSHFailure("ProxyJump is not implemented on iOS; this host was not connected directly.") }
            try host.validate()
            if let credential, credential.kind == .password { username = credential.username }
            else { username = host.username }
            if let jump = host.jumpserver {
                let values = [username, jump.username, jump.asset]
                guard values.allSatisfy({ !$0.isEmpty && $0.utf8.count <= 256 && !$0.contains("@") && !$0.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) }), jump.asset.utf8.count <= 253 else {
                    throw SSHFailure("Invalid JumpServer login, asset or username.")
                }
                username = "\(username)@\(jump.username)@\(jump.asset)"
            }
            guard !username.isEmpty, username.utf8.count <= 256, !username.utf8.contains(0) else { throw SSHFailure("Invalid SSH username.") }
            guard Self.initialization == 0 else { throw SSHFailure("libssh2 initialization failed.") }
            try connectSocket()
            guard let connection = libssh2_session_init_ex(nil, nil, nil, Unmanaged.passUnretained(self).toOpaque()) else {
                throw SSHFailure("Cannot allocate SSH session.")
            }
            session = connection
            libssh2_session_set_blocking(connection, 0)
            let preferences: [(Int32, String)] = [
                (LIBSSH2_METHOD_KEX, "curve25519-sha256,curve25519-sha256@libssh.org,ecdh-sha2-nistp256,ecdh-sha2-nistp384,ecdh-sha2-nistp521,diffie-hellman-group14-sha256,diffie-hellman-group-exchange-sha256"),
                (LIBSSH2_METHOD_HOSTKEY, "ssh-ed25519,ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521,rsa-sha2-512,rsa-sha2-256"),
                (LIBSSH2_METHOD_SIGN_ALGO, "ssh-ed25519,ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521,rsa-sha2-512,rsa-sha2-256"),
                (LIBSSH2_METHOD_CRYPT_CS, "chacha20-poly1305@openssh.com,aes256-gcm@openssh.com,aes128-gcm@openssh.com,aes256-ctr,aes192-ctr,aes128-ctr"),
                (LIBSSH2_METHOD_CRYPT_SC, "chacha20-poly1305@openssh.com,aes256-gcm@openssh.com,aes128-gcm@openssh.com,aes256-ctr,aes192-ctr,aes128-ctr"),
                (LIBSSH2_METHOD_MAC_CS, "hmac-sha2-512-etm@openssh.com,hmac-sha2-256-etm@openssh.com,hmac-sha2-512,hmac-sha2-256"),
                (LIBSSH2_METHOD_MAC_SC, "hmac-sha2-512-etm@openssh.com,hmac-sha2-256-etm@openssh.com,hmac-sha2-512,hmac-sha2-256")
            ]
            for (method, names) in preferences { try requireSuccess(libssh2_session_method_pref(connection, method, names), "Configure SSH algorithms") }
            try requireSuccess(try retry { libssh2_session_handshake(connection, socketFD) }, "SSH handshake")
            try verifyHostKey()
            emit(self, .state("authenticating"))
            try authenticate()
            password = nil; privateKey = nil
            terminal = try retryPointer { libssh2_channel_open_ex(connection, "session", 7, 2_097_152, 32_768, nil, 0) }
            guard let terminal else { throw lastError("Cannot open terminal") }
            try requireSuccess(try retry { libssh2_channel_request_pty_ex(terminal, "xterm-256color", 14, nil, 0, 80, 24, 0, 0) }, "Request PTY")
            try requireSuccess(try retry { libssh2_channel_process_startup(terminal, "shell", 5, nil, 0) }, "Start shell")
            terminalReady = true
            emit(self, .state("connected"))
            while true {
                try checkCancellation()
                try pumpTerminal()
                mailbox.lock()
                let operation = operations.isEmpty ? nil : operations.removeFirst()
                mailbox.unlock()
                if let operation { operation.run(self) }
                else {
                    mailbox.lock()
                    let backpressured = outputBytes >= 262_144 && operations.isEmpty && !cancelled
                    if backpressured { _ = mailbox.wait(until: Date().addingTimeInterval(0.05)) }
                    mailbox.unlock()
                    if !backpressured { try waitSocket() }
                }
            }
        } catch is CancellationError { emit(self, .state("closed")) }
        catch let exit as SSHRemoteExit {
            if exit.status != 0 { emit(self, .error("The remote terminal exited with status \(exit.status).")) }
            emit(self, .state("closed"))
        }
        catch {
            emit(self, .error(error.localizedDescription)); emit(self, .state("failed"))
        }
    }

    private func connectSocket() throws {
        var hints = addrinfo()
        hints.ai_socktype = SOCK_STREAM; hints.ai_protocol = IPPROTO_TCP
        var addresses: UnsafeMutablePointer<addrinfo>?
        let result = getaddrinfo(host.hostname, String(host.port), &hints, &addresses)
        guard result == 0 else { throw SSHFailure("DNS: \(String(cString: gai_strerror(result)))") }
        defer { freeaddrinfo(addresses) }
        var address = addresses
        var failure = "No TCP address was returned."
        while let candidate = address {
            try checkCancellation()
            let info = candidate.pointee
            let fd = Darwin.socket(info.ai_family, info.ai_socktype, info.ai_protocol)
            if fd < 0 { throw posixError("Create socket") }
            socketFD = fd
            do {
                guard fcntl(fd, F_SETFL, O_NONBLOCK) == 0 else { throw posixError("Set nonblocking socket") }
                var noSignal: Int32 = 1
                guard setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size)) == 0 else { throw posixError("Configure socket") }
                if Darwin.connect(fd, info.ai_addr, info.ai_addrlen) != 0 {
                    guard errno == EINPROGRESS else { throw posixError("Connect") }
                    let deadline = ProcessInfo.processInfo.systemUptime + 20
                    while true {
                        try checkCancellation()
                        var pollFD = pollfd(fd: fd, events: Int16(POLLOUT), revents: 0)
                        let ready = Darwin.poll(&pollFD, 1, 50)
                        if ready < 0, errno != EINTR { throw posixError("Connect poll") }
                        if ready > 0 { break }
                        guard ProcessInfo.processInfo.systemUptime < deadline else { throw SSHFailure("TCP connection timed out.") }
                    }
                    var status: Int32 = 0
                    var length = socklen_t(MemoryLayout<Int32>.size)
                    guard getsockopt(fd, SOL_SOCKET, SO_ERROR, &status, &length) == 0 else { throw posixError("Connect status") }
                    if status != 0 { throw SSHFailure("Connect: \(String(cString: strerror(status)))") }
                }
                return
            } catch is CancellationError { throw CancellationError() }
            catch { failure = error.localizedDescription; Darwin.close(fd); socketFD = -1 }
            address = info.ai_next
        }
        throw SSHFailure(failure)
    }

    private func verifyHostKey() throws {
        guard let session else { throw SSHFailure("SSH session is unavailable.") }
        var length = 0
        var type: Int32 = 0
        guard let bytes = libssh2_session_hostkey(session, &length, &type), length > 0 else { throw lastError("Read server host key") }
        let key = Data(bytes: bytes, count: length)
        let records = knownHosts.filter { $0.hostname == host.hostname && $0.port == host.port }
        if !records.isEmpty {
            guard records.contains(where: { $0.keyType == Int(type) && $0.key == key.base64EncodedString() }) else {
                throw SSHFailure("The host key for \(host.hostname):\(host.port) has changed. Connection refused; review the saved host key before reconnecting.")
            }
            return
        }
        let fingerprint = "SHA256:" + Data(SHA256.hash(data: key)).base64EncodedString().replacingOccurrences(of: "=", with: "")
        let response = try ask(kind: .hostTrust, name: "\(host.hostname):\(host.port)",
                               instruction: "Verify this server fingerprint through a trusted channel before accepting.",
                               prompts: [], fingerprint: fingerprint)
        guard response.trust else { throw SSHFailure("The server host key was not trusted.") }
        let record = KnownHost(hostname: host.hostname, port: host.port, keyType: Int(type), key: key.base64EncodedString())
        let id = UUID()
        try waitForAnswer(id: id) { emit(self, .persistTrust(record, id)) }
    }

    private func authenticationMethods() throws -> Set<String> {
        guard let session else { throw SSHFailure("SSH session is unavailable.") }
        let value: UnsafeMutablePointer<CChar>? = try retryPointer(allowAuthenticated: true) {
            libssh2_userauth_list(session, username, UInt32(username.utf8.count))
        }
        return value.map { Set(String(cString: $0).split(separator: ",").map(String.init)) } ?? []
    }

    private func authenticate() throws {
        guard let session else { throw SSHFailure("SSH session is unavailable.") }
        let keyText: String?
        if credential?.kind == .sshKey {
            guard credential?.storedPrivateKey == true else {
                throw SSHFailure("请先在手机凭据库导入私钥；identityFile 是源设备的本地引用，不能在手机读取。")
            }
            guard let privateKey else {
                throw SSHFailure("The selected SSH credential has no private key.")
            }
            keyText = privateKey
        } else {
            guard credential != nil || host.identityFile.isEmpty else {
                throw SSHFailure("请先在手机凭据库导入私钥；identityFile 是源设备的本地引用，不能在手机读取。")
            }
            keyText = nil
        }
        var attemptedKey = false
        var failure = ""
        while libssh2_userauth_authenticated(session) == 0 {
            try checkCancellation()
            let methods = try authenticationMethods()
            if libssh2_userauth_authenticated(session) != 0 { break }
            let result: Int32
            if let keyText, !attemptedKey, methods.contains("publickey") {
                attemptedKey = true
                let encrypted = try isEncryptedPrivateKey(keyText)
                var passphrase: String?
                if encrypted {
                    passphrase = try ask(kind: .keyPassphrase, name: "Private key passphrase", instruction: "", prompts: [.init(id: 0, text: "Passphrase:", echo: false)]).responses.first
                }
                result = try retry {
                    libssh2_userauth_publickey_frommemory(session, username, username.utf8.count, nil, 0,
                                                        keyText, keyText.utf8.count, passphrase)
                }
                if result == LIBSSH2_ERROR_FILE { throw lastError("Read or decrypt private key") }
            } else if methods.contains("password"), !usedSavedPassword, let password {
                usedSavedPassword = true
                result = try retry { libssh2_userauth_password_ex(session, username, UInt32(username.utf8.count), password, UInt32(password.utf8.count), nil) }
            } else if methods.contains("keyboard-interactive") {
                callbackError = nil
                result = try retry { libssh2_userauth_keyboard_interactive_ex(session, username, UInt32(username.utf8.count), Self.keyboardInteractive) }
                if let callbackError { throw callbackError }
            } else if methods.contains("password") {
                let reply = try ask(kind: .password, name: "\(username)@\(host.hostname)", instruction: failure,
                                    prompts: [.init(id: 0, text: "Password:", echo: false)])
                guard let value = reply.responses.first else { throw SSHFailure("No password was supplied.") }
                result = try retry { libssh2_userauth_password_ex(session, username, UInt32(username.utf8.count), value, UInt32(value.utf8.count), nil) }
            } else { throw SSHFailure("No supported authentication method remains (\(methods.sorted().joined(separator: ", "))). \(failure)") }
            if result != 0 {
                failure = lastError("Authentication").localizedDescription
                guard result == LIBSSH2_ERROR_AUTHENTICATION_FAILED || result == LIBSSH2_ERROR_PUBLICKEY_UNVERIFIED else {
                    throw lastError("Authentication")
                }
            }
        }
    }

    private static let keyboardInteractive: @convention(c) (UnsafePointer<CChar>?, Int32, UnsafePointer<CChar>?, Int32, Int32, UnsafePointer<LIBSSH2_USERAUTH_KBDINT_PROMPT>?, UnsafeMutablePointer<LIBSSH2_USERAUTH_KBDINT_RESPONSE>?, UnsafeMutablePointer<UnsafeMutableRawPointer?>?) -> Void = { name, nameLength, instruction, instructionLength, count, prompts, responses, context in
        guard let context = context?.pointee, let responses, count >= 0 else { return }
        let owner = Unmanaged<SSHWorker>.fromOpaque(context).takeUnretainedValue()
        do {
            let title = name.map { String(decoding: UnsafeBufferPointer(start: UnsafeRawPointer($0).assumingMemoryBound(to: UInt8.self), count: Int(nameLength)), as: UTF8.self) } ?? ""
            let detail = instruction.map { String(decoding: UnsafeBufferPointer(start: UnsafeRawPointer($0).assumingMemoryBound(to: UInt8.self), count: Int(instructionLength)), as: UTF8.self) } ?? ""
            var values = [String](repeating: "", count: Int(count))
            var pending: [AuthenticationPrompt] = []
            for index in 0..<Int(count) {
                guard let prompt = prompts?[index], let bytes = prompt.text else { throw SSHFailure("Invalid keyboard-interactive prompt.") }
                let text = String(decoding: UnsafeBufferPointer(start: bytes, count: prompt.length), as: UTF8.self)
                let match = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let recognized = match == "password:" || match == "\(owner.username)@\(owner.host.hostname)'s password:".lowercased()
                if prompt.echo == 0, recognized, !owner.usedSavedPassword, let password = owner.password {
                    values[index] = password; owner.usedSavedPassword = true
                } else { pending.append(.init(id: index, text: text, echo: prompt.echo != 0)) }
            }
            if !pending.isEmpty {
                let reply = try owner.ask(kind: .keyboardInteractive, name: title, instruction: detail, prompts: pending)
                for (index, prompt) in pending.enumerated() { values[prompt.id] = reply.responses[index] }
            }
            for (index, value) in values.enumerated() {
                let bytes = Array(value.utf8)
                guard let buffer = malloc(bytes.count + 1) else { throw SSHFailure("Cannot allocate authentication response.") }
                bytes.withUnsafeBytes { if let base = $0.baseAddress { buffer.copyMemory(from: base, byteCount: $0.count) } }
                buffer.storeBytes(of: UInt8(0), toByteOffset: bytes.count, as: UInt8.self)
                responses[index].text = buffer.assumingMemoryBound(to: CChar.self)
                responses[index].length = UInt32(bytes.count)
            }
        } catch {
            owner.callbackError = error
            // A cancelled callback must never send empty/partial credentials.
            Darwin.shutdown(owner.socketFD, SHUT_RDWR)
        }
    }

    private func isEncryptedPrivateKey(_ text: String) throws -> Bool {
        if text.contains("-----BEGIN ENCRYPTED PRIVATE KEY-----") || text.contains("Proc-Type: 4,ENCRYPTED") { return true }
        guard text.hasPrefix("-----BEGIN OPENSSH PRIVATE KEY-----") else { return false }
        let base64 = text.split(whereSeparator: \.isNewline).filter { !$0.hasPrefix("-----") }.joined()
        guard let data = Data(base64Encoded: base64), data.count >= 19,
              data.prefix(15) == Data("openssh-key-v1\0".utf8) else { throw SSHFailure("Invalid OpenSSH private key.") }
        let length = data[15..<19].reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
        guard length <= data.count - 19 else { throw SSHFailure("Invalid OpenSSH private-key cipher.") }
        return data[19..<19 + Int(length)] != Data("none".utf8)
    }

    private func ask(kind: AuthenticationChallenge.Kind, name: String, instruction: String,
                     prompts: [AuthenticationPrompt], fingerprint: String? = nil) throws -> Answer {
        let value = AuthenticationChallenge(id: UUID(), kind: kind, name: name, instruction: instruction,
                                            prompts: prompts, fingerprint: fingerprint)
        defer { emit(self, .clearChallenge(value.id)) }
        let answer = try waitForAnswer(id: value.id) { emit(self, .challenge(value)) }
        guard answer.responses.count == prompts.count else { throw SSHFailure("Authentication response count does not match the server challenge.") }
        return answer
    }

    @discardableResult
    private func waitForAnswer(id: UUID, publish: () -> Void) throws -> Answer {
        mailbox.lock(); awaitingID = id; answerResult = nil; mailbox.unlock()
        let started = ProcessInfo.processInfo.systemUptime
        defer { userWait += ProcessInfo.processInfo.systemUptime - started }
        publish()
        mailbox.lock()
        defer { awaitingID = nil; answerResult = nil; mailbox.unlock() }
        let deadline = Date().addingTimeInterval(300)
        while answerResult == nil && !cancelled {
            if !mailbox.wait(until: deadline) { throw SSHFailure("Authentication confirmation timed out.") }
        }
        if cancelled { throw CancellationError() }
        guard let answerResult else { throw SSHFailure("Authentication response is unavailable.") }
        return try answerResult.get()
    }

    private func pumpTerminal() throws {
        guard terminalReady, let terminal else { return }
        mailbox.lock()
        pendingInput.append(contentsOf: incoming); incoming.removeAll(keepingCapacity: true)
        if sizeInProgress == nil, let size = requestedSize { sizeInProgress = size; requestedSize = nil }
        mailbox.unlock()
        if let size = sizeInProgress {
            let result = libssh2_channel_request_pty_size_ex(terminal, Int32(size.0), Int32(size.1), 0, 0)
            if result == 0 { sizeInProgress = nil }
            else if result != LIBSSH2_ERROR_EAGAIN { throw lastError("Resize PTY") }
        }
        if let bytes = pendingInput.first {
            let count = bytes.withUnsafeBytes { buffer in
                libssh2_channel_write_ex(terminal, 0, buffer.baseAddress!.advanced(by: inputOffset).assumingMemoryBound(to: CChar.self), bytes.count - inputOffset)
            }
            if count > 0 {
                inputOffset += count
                mailbox.lock(); inputBytes -= count; mailbox.unlock()
                if inputOffset == bytes.count { pendingInput.removeFirst(); inputOffset = 0 }
            } else if count < 0, count != Int(LIBSSH2_ERROR_EAGAIN) { throw lastError("Write terminal") }
        }
        var buffer = [UInt8](repeating: 0, count: 32_768)
        for stream: Int32 in [0, 1] {
            mailbox.lock(); let canRead = outputBytes < 262_144; mailbox.unlock()
            if !canRead { break }
            let count = buffer.withUnsafeMutableBytes { libssh2_channel_read_ex(terminal, stream, $0.baseAddress!.assumingMemoryBound(to: CChar.self), $0.count) }
            if count > 0 {
                mailbox.lock(); outputBytes += count; mailbox.unlock()
                emit(self, .output(Data(buffer.prefix(count))))
            } else if count < 0, count != Int(LIBSSH2_ERROR_EAGAIN) { throw lastError("Read terminal") }
        }
        if libssh2_channel_eof(terminal) != 0 { throw SSHRemoteExit(status: libssh2_channel_get_exit_status(terminal)) }
    }

    private func waitSocket() throws {
        try checkCancellation()
        var events = Int16(POLLIN)
        if let session, libssh2_session_block_directions(session) & LIBSSH2_SESSION_BLOCK_OUTBOUND != 0 { events |= Int16(POLLOUT) }
        var descriptor = pollfd(fd: socketFD, events: events, revents: 0)
        let result = Darwin.poll(&descriptor, 1, 50)
        if result < 0, errno != EINTR { throw posixError("SSH poll") }
        if descriptor.revents & Int16(POLLNVAL) != 0 { throw SSHFailure("The SSH socket is invalid.") }
    }

    private func retry(_ operation: () -> Int32) throws -> Int32 {
        let start = ProcessInfo.processInfo.systemUptime
        let initialUserWait = userWait
        while true {
            try checkCancellation()
            let result = operation()
            if result != LIBSSH2_ERROR_EAGAIN { return result }
            guard ProcessInfo.processInfo.systemUptime - start - (userWait - initialUserWait) < 30 else { throw SSHFailure("SSH operation timed out.") }
            try pumpTerminal(); try waitSocket()
        }
    }

    private func retryPointer<T>(allowAuthenticated: Bool = false, _ operation: () -> UnsafeMutablePointer<T>?) throws -> UnsafeMutablePointer<T>? {
        let start = ProcessInfo.processInfo.systemUptime
        while true {
            try checkCancellation()
            if let result = operation() { return result }
            if allowAuthenticated, libssh2_userauth_authenticated(session) != 0 { return nil }
            guard libssh2_session_last_errno(session) == LIBSSH2_ERROR_EAGAIN else { throw lastError("SSH operation") }
            guard ProcessInfo.processInfo.systemUptime - start < 30 else { throw SSHFailure("SSH operation timed out.") }
            try pumpTerminal(); try waitSocket()
        }
    }

    private func retryPointer(_ operation: () -> OpaquePointer?) throws -> OpaquePointer {
        let start = ProcessInfo.processInfo.systemUptime
        while true {
            try checkCancellation()
            if let result = operation() { return result }
            guard libssh2_session_last_errno(session) == LIBSSH2_ERROR_EAGAIN else { throw lastError("SSH operation") }
            guard ProcessInfo.processInfo.systemUptime - start < 30 else { throw SSHFailure("SSH operation timed out.") }
            try pumpTerminal(); try waitSocket()
        }
    }

    private func requireSuccess(_ result: Int32, _ context: String) throws {
        guard result == 0 else { throw lastError(context) }
    }

    private func lastError(_ context: String) -> SSHFailure {
        var text: UnsafeMutablePointer<CChar>?
        var length: Int32 = 0
        let code = libssh2_session_last_error(session, &text, &length, 0)
        let message = text.map { String(decoding: UnsafeBufferPointer(start: UnsafeRawPointer($0).assumingMemoryBound(to: UInt8.self), count: Int(length)), as: UTF8.self) } ?? "SSH error \(code)"
        let sftpCode = code == LIBSSH2_ERROR_SFTP_PROTOCOL ? sftp.map { "; SFTP \(libssh2_sftp_last_error($0))" } ?? "" : ""
        return SSHFailure("\(context): \(message) (\(code)\(sftpCode))")
    }

    private func posixError(_ context: String) -> SSHFailure { SSHFailure("\(context): \(String(cString: strerror(errno)))") }

    private func sftpSession() throws -> OpaquePointer {
        if let sftp { return sftp }
        let opened = try retryPointer { libssh2_sftp_init(session) }
        sftp = opened
        return opened
    }

    private func validateRemotePath(_ path: String) throws {
        guard !path.isEmpty, !path.utf8.contains(0), path.utf8.count <= UInt32.max else { throw SSHFailure("Invalid remote path.") }
    }

    private func openRemote(_ path: String, flags: UInt, type: Int32) throws -> OpaquePointer {
        try validateRemotePath(path)
        let sftp = try sftpSession()
        let handle = try retryPointer { libssh2_sftp_open_ex(sftp, path, UInt32(path.utf8.count), flags, 0o600, type) }
        remoteHandles.insert(handle)
        return handle
    }

    private func closeRemote(_ handle: OpaquePointer) throws {
        let result = try retry {
            let result = libssh2_sftp_close_handle(handle)
            // libssh2 frees the handle on every result except EAGAIN, including
            // a server CLOSE error. Retrying such an error would use freed memory.
            if result != LIBSSH2_ERROR_EAGAIN { remoteHandles.remove(handle) }
            return result
        }
        try requireSuccess(result, "Close remote handle")
    }

    private func releaseRemote(_ handle: OpaquePointer) {
        guard remoteHandles.contains(handle) else { return }
        do { try closeRemote(handle) }
        catch { emit(self, .error("Remote handle cleanup failed: \(error.localizedDescription)")) }
    }

    func list(path: String) throws -> [RemoteFileEntry] {
        let directory = try openRemote(path, flags: 0, type: LIBSSH2_SFTP_OPENDIR)
        defer { releaseRemote(directory) }
        var entries: [RemoteFileEntry] = []
        var name = [CChar](repeating: 0, count: 32_768)
        while true {
            var attributes = LIBSSH2_SFTP_ATTRIBUTES()
            let count = try retry { Int32(libssh2_sftp_readdir_ex(directory, &name, name.count, nil, 0, &attributes)) }
            if count == 0 { break }
            guard count > 0 else { throw lastError("List remote directory") }
            let rawName = name.prefix(Int(count)).map { UInt8(bitPattern: $0) }
            guard let filename = String(bytes: rawName, encoding: .utf8), !filename.contains("/"), !filename.utf8.contains(0) else {
                throw SSHFailure("The server returned a filename that cannot be represented as a UTF-8 path.")
            }
            if filename == "." || filename == ".." { continue }
            guard attributes.flags & UInt(LIBSSH2_SFTP_ATTR_PERMISSIONS) != 0 else { throw SSHFailure("The server did not return the entry's file type.") }
            let type = attributes.permissions & UInt(LIBSSH2_SFTP_S_IFMT)
            let child = path.hasSuffix("/") ? path + filename : path + "/" + filename
            entries.append(.init(name: filename, path: child, isDirectory: type == UInt(LIBSSH2_SFTP_S_IFDIR),
                                 isSymlink: type == UInt(LIBSSH2_SFTP_S_IFLNK), size: attributes.filesize,
                                 modifiedAt: attributes.flags & UInt(LIBSSH2_SFTP_ATTR_ACMODTIME) != 0 ? UInt64(attributes.mtime) : nil))
            try pumpTerminal()
        }
        try closeRemote(directory)
        return entries
    }

    func download(path: String, to destination: URL) throws {
        let remote = try openRemote(path, flags: UInt(LIBSSH2_FXF_READ), type: LIBSSH2_SFTP_OPENFILE)
        defer { releaseRemote(remote) }
        let temporary = destination.deletingLastPathComponent().appendingPathComponent(".termfaro-\(UUID().uuidString).part")
        let fd = Darwin.open(temporary.path, O_WRONLY | O_CREAT | O_EXCL, 0o600)
        guard fd >= 0 else { throw posixError("Create download") }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var fileOpen = true
        do {
            var buffer = [UInt8](repeating: 0, count: 65_536)
            while true {
                let count = try retry { Int32(libssh2_sftp_read(remote, &buffer, buffer.count)) }
                if count == 0 { break }
                guard count > 0 else { throw lastError("Download") }
                try file.write(contentsOf: Data(buffer.prefix(Int(count))))
                try pumpTerminal()
            }
            try closeRemote(remote)
            try file.synchronize(); try file.close(); fileOpen = false
            // RENAME_EXCL atomically preserves an existing local target, including
            // case/normalization aliases on the actual destination filesystem.
            guard renameatx_np(AT_FDCWD, temporary.path, AT_FDCWD, destination.path, UInt32(RENAME_EXCL)) == 0 else { throw posixError("Commit download") }
        } catch {
            let original = error
            do {
                if fileOpen { try file.close(); fileOpen = false }
                try FileManager.default.removeItem(at: temporary)
            }
            catch { throw SSHFailure("\(original.localizedDescription) Download cleanup failed at \(temporary.path): \(error.localizedDescription)") }
            throw original
        }
    }

    func upload(from source: URL, to path: String) throws {
        try validateRemotePath(path)
        let file = try FileHandle(forReadingFrom: source)
        let slash = path.lastIndex(of: "/")
        let directory = slash.map { String(path[...$0]) } ?? ""
        let temporary = directory + ".termfaro-\(UUID().uuidString).part"
        let remote = try openRemote(temporary, flags: UInt(LIBSSH2_FXF_WRITE | LIBSSH2_FXF_CREAT | LIBSSH2_FXF_EXCL), type: LIBSSH2_SFTP_OPENFILE)
        defer { releaseRemote(remote) }
        var fileOpen = true
        do {
            while let bytes = try file.read(upToCount: 65_536), !bytes.isEmpty {
                var offset = 0
                try bytes.withUnsafeBytes { buffer in
                    while offset < bytes.count {
                        let count = try retry { Int32(libssh2_sftp_write(remote, buffer.baseAddress!.advanced(by: offset).assumingMemoryBound(to: CChar.self), bytes.count - offset)) }
                        guard count > 0 else { throw lastError("Upload") }
                        offset += Int(count)
                        try pumpTerminal()
                    }
                }
            }
            try file.close(); fileOpen = false
            try closeRemote(remote)
            guard let sftp else { throw SSHFailure("SFTP is unavailable.") }
            try requireSuccess(try retry { libssh2_sftp_rename_ex(sftp, temporary, UInt32(temporary.utf8.count), path, UInt32(path.utf8.count), 0) }, "Commit upload without overwrite")
        } catch {
            let original = error
            do {
                if fileOpen { try file.close(); fileOpen = false }
                if remoteHandles.contains(remote) { try closeRemote(remote) }
                guard let sftp else { throw SSHFailure("SFTP is unavailable.") }
                try requireSuccess(try retry { libssh2_sftp_unlink_ex(sftp, temporary, UInt32(temporary.utf8.count)) }, "Remove incomplete upload")
            } catch { throw SSHFailure("\(original.localizedDescription) Upload cleanup failed at \(temporary): \(error.localizedDescription)") }
            throw original
        }
    }

    private func cleanup() {
        if socketFD >= 0 { Darwin.shutdown(socketFD, SHUT_RDWR) }
        if let session {
            libssh2_session_set_blocking(session, 1)
            libssh2_session_set_timeout(session, 1_000)
            for handle in remoteHandles { _ = libssh2_sftp_close_handle(handle) }
            remoteHandles.removeAll()
            if let sftp { _ = libssh2_sftp_shutdown(sftp) }
            if let terminal { _ = libssh2_channel_free(terminal) }
            _ = libssh2_session_free(session)
        }
        if socketFD >= 0 { Darwin.close(socketFD); socketFD = -1 }
        terminal = nil; sftp = nil; session = nil
    }
}
