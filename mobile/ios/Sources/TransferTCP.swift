import Foundation
import Network
import dnssd

enum TransferNetworkError: LocalizedError, Equatable {
    case localNetworkDenied
    case bonjourAuthorizationFailed
    case invalidBonjourDeclaration(String)

    init?(_ error: NWError, reason: NWPath.UnsatisfiedReason? = nil) {
        if error == .dns(DNSServiceErrorType(kDNSServiceErr_PolicyDenied)) || reason == .localNetworkDenied {
            self = .localNetworkDenied
        } else if error == .dns(DNSServiceErrorType(kDNSServiceErr_NoAuth)) {
            self = .bonjourAuthorizationFailed
        } else { return nil }
    }

    var errorDescription: String? {
        switch self {
        case .localNetworkDenied:
            return "本地网络访问未获允许。请打开系统设置，为 Termfaro 开启“本地网络”，返回后点击重试。拒绝后系统不会因重试而再次弹出授权。"
        case .bonjourAuthorizationFailed:
            return "系统未授权 Bonjour 服务发现（NoAuth，-65555）。请检查本地网络权限；若通过 LiveContainer 等容器运行，容器宿主也必须声明 _termfaro._tcp，仅修改 Termfaro 无法补齐宿主授权。此错误不等于用户已拒绝权限。"
        case .invalidBonjourDeclaration(let detail):
            return "当前运行环境的附近传输配置不完整：\(detail)。请检查安装包和签名配置；通过容器运行时，还需容器宿主声明该服务。"
        }
    }
}

final class TransferTCP: @unchecked Sendable {
    private enum Destination {
        case direct(NWEndpoint)
        case applePeer(String)
    }

    private let destination: Destination
    private let queue = DispatchQueue(label: "vip.kodify.termfaro.transfer")
    // Network callbacks and every continuation transition run on this queue.
    private var connection: NWConnection?
    private var browser: NWBrowser?
    private var started = false
    private var ready = false
    private var cancelled = false
    private var connecting: CheckedContinuation<Void, Error>?
    private var sending: CheckedContinuation<Void, Error>?
    private var receiving: CheckedContinuation<Data, Error>?

    init(address: String, port: UInt16) {
        destination = .direct(.hostPort(host: NWEndpoint.Host(address), port: NWEndpoint.Port(rawValue: port)!))
    }

    init(offer: TransferOffer) {
        if offer.version == 1 {
            destination = .direct(.hostPort(host: NWEndpoint.Host(offer.address!), port: NWEndpoint.Port(rawValue: offer.port!)!))
        } else {
            destination = .applePeer(offer.peerServiceName)
        }
    }

    deinit {
        browser?.cancel()
        connection?.cancel()
    }

    func connect() async throws {
        try await withTaskCancellationHandler {
            try Task.checkCancellation()
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                queue.async { [self] in
                    guard !cancelled else { continuation.resume(throwing: CancellationError()); return }
                    guard !started else { continuation.resume(throwing: StoreError.invalid("传输连接已经开始。")); return }
                    started = true
                    connecting = continuation
                    switch destination {
                    case .direct(let endpoint): startConnection(endpoint, peerToPeer: false)
                    case .applePeer(let serviceName): discover(serviceName)
                    }
                }
            }
        } onCancel: { self.cancel() }
    }

    private func discover(_ serviceName: String) {
        #if os(iOS)
        do { try Self.validateBonjourDeclaration(Bundle.main) }
        catch { finish(error); return }
        #endif
        let parameters = NWParameters.tcp
        parameters.includePeerToPeer = true
        let browser = NWBrowser(for: .bonjour(type: TransferOffer.peerServiceType, domain: "local."), using: parameters)
        self.browser = browser
        browser.stateUpdateHandler = { [weak self, weak browser] state in
            guard let self, let browser, self.browser === browser, !self.cancelled else { return }
            switch state {
            case .waiting(let error):
                if let failure = TransferNetworkError(error) { self.finish(failure) }
            case .failed(let error): self.finishNetworkError(error)
            case .cancelled: self.finish(CancellationError())
            default: break
            }
        }
        browser.browseResultsChangedHandler = { [weak self, weak browser] results, _ in
            guard let self, let browser, self.browser === browser, !self.cancelled, self.connection == nil else { return }
            let match = results.first { result in
                guard case .service(let name, let type, let domain, _) = result.endpoint else { return false }
                return name == serviceName && type == TransferOffer.peerServiceType && domain == "local."
            }
            guard let match else { return }
            self.stopBrowsing()
            self.startConnection(match.endpoint, peerToPeer: true)
        }
        browser.start(queue: queue)
    }

    private func stopBrowsing() {
        guard let browser else { return }
        self.browser = nil
        browser.stateUpdateHandler = nil
        browser.browseResultsChangedHandler = nil
        browser.cancel()
    }

    private func startConnection(_ endpoint: NWEndpoint, peerToPeer: Bool) {
        let parameters = NWParameters.tcp
        parameters.includePeerToPeer = peerToPeer
        let connection = NWConnection(to: endpoint, using: parameters)
        self.connection = connection
        connection.stateUpdateHandler = { [weak self, weak connection] state in
            guard let self, let connection, self.connection === connection, !self.cancelled else { return }
            switch state {
            case .ready:
                self.ready = true
                let continuation = self.connecting
                self.connecting = nil
                continuation?.resume()
            case .waiting(let error):
                if let failure = TransferNetworkError(error, reason: connection.currentPath?.unsatisfiedReason) { self.finish(failure) }
            case .failed(let error): self.finishNetworkError(error)
            case .cancelled: self.finish(CancellationError())
            default: break
            }
        }
        connection.pathUpdateHandler = { [weak self, weak connection] path in
            guard let self, let connection, self.connection === connection, !self.cancelled else { return }
            if path.status == .unsatisfied, path.unsatisfiedReason == .localNetworkDenied {
                self.finish(TransferNetworkError.localNetworkDenied)
            }
        }
        connection.start(queue: queue)
    }

    func sendFrame(_ bytes: Data) async throws {
        guard bytes.count <= TransferHandshake.maximumFrame else { throw StoreError.invalid("传输帧过大。") }
        let length = UInt32(bytes.count)
        let header = Data([UInt8(length >> 24), UInt8((length >> 16) & 255), UInt8((length >> 8) & 255), UInt8(length & 255)])
        try await withTaskCancellationHandler {
            try Task.checkCancellation()
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                queue.async { [self] in
                    guard !cancelled else { continuation.resume(throwing: CancellationError()); return }
                    guard ready, let connection else { continuation.resume(throwing: StoreError.invalid("传输连接尚未就绪。")); return }
                    guard sending == nil else { continuation.resume(throwing: StoreError.invalid("请等待当前传输帧发送完成。")); return }
                    sending = continuation
                    connection.send(content: header + bytes, completion: .contentProcessed { [weak self] error in
                        guard let self, let continuation = self.sending else { return }
                        self.sending = nil
                        if let error {
                            let failure = self.networkError(error)
                            continuation.resume(throwing: failure); self.finish(failure)
                        }
                        else { continuation.resume() }
                    })
                }
            }
        } onCancel: { self.cancel() }
    }

    func receiveFrame(maximum: Int) async throws -> Data {
        let header = try await receiveExactly(4)
        let size = header.reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
        guard size >= 28, size <= maximum else { throw StoreError.invalid("电脑发送了无效大小的传输帧。") }
        return try await receiveExactly(Int(size))
    }

    private func receiveExactly(_ count: Int) async throws -> Data {
        var result = Data(capacity: count)
        while result.count < count {
            try Task.checkCancellation()
            let remaining = count - result.count
            let bytes: Data = try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Data, Error>) in
                    queue.async { [self] in
                        guard !cancelled else { continuation.resume(throwing: CancellationError()); return }
                        guard ready, let connection else { continuation.resume(throwing: StoreError.invalid("传输连接尚未就绪。")); return }
                        guard receiving == nil else { continuation.resume(throwing: StoreError.invalid("不能同时读取两个传输帧。")); return }
                        receiving = continuation
                        connection.receive(minimumIncompleteLength: 1, maximumLength: min(65536, remaining)) { [weak self] data, _, complete, error in
                            guard let self, let continuation = self.receiving else { return }
                            self.receiving = nil
                            if let error {
                                let failure = self.networkError(error)
                                continuation.resume(throwing: failure); self.finish(failure)
                            }
                            else if let data, !data.isEmpty { continuation.resume(returning: data) }
                            else {
                                let error = StoreError.invalid(complete ? "电脑已结束传输。" : "收到空传输数据。")
                                continuation.resume(throwing: error)
                                self.finish(error)
                            }
                        }
                    }
                }
            } onCancel: { self.cancel() }
            result.append(bytes)
        }
        return result
    }

    static func validateBonjourDeclaration(_ bundle: Bundle) throws {
        guard let services = bundle.object(forInfoDictionaryKey: "NSBonjourServices") as? [String],
              services.contains(TransferOffer.peerServiceType) else {
            throw TransferNetworkError.invalidBonjourDeclaration("NSBonjourServices 未声明 \(TransferOffer.peerServiceType)")
        }
        guard let description = bundle.object(forInfoDictionaryKey: "NSLocalNetworkUsageDescription") as? String,
              !description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw TransferNetworkError.invalidBonjourDeclaration("NSLocalNetworkUsageDescription 缺失或为空")
        }
    }

    private func networkError(_ error: NWError) -> Error {
        if let failure = TransferNetworkError(error, reason: connection?.currentPath?.unsatisfiedReason) { return failure }
        return error
    }

    private func finishNetworkError(_ error: NWError) { finish(networkError(error)) }

    private func finish(_ error: Error) {
        guard !cancelled else { return }
        cancelled = true
        ready = false
        stopBrowsing()
        connection?.stateUpdateHandler = nil
        connection?.pathUpdateHandler = nil
        connection?.cancel()
        connection = nil
        let connect = connecting; connecting = nil
        let send = sending; sending = nil
        let receive = receiving; receiving = nil
        connect?.resume(throwing: error)
        send?.resume(throwing: error)
        receive?.resume(throwing: error)
    }

    func cancel() { queue.async { [self] in finish(CancellationError()) } }
}
