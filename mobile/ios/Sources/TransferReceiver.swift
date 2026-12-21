import Foundation
import SwiftUI

@MainActor
final class TransferReceiver: ObservableObject {
    enum State { case scanning, connecting, waiting, preview, importing, finished, failed }
    @Published private(set) var state: State = .scanning
    @Published private(set) var code: String?
    @Published private(set) var address = ""
    @Published private(set) var preview: TransferImportPreview?
    @Published private(set) var message: String?
    @Published private(set) var networkError: TransferNetworkError?
    private var offer: TransferOffer?
    private var connection: TransferTCP?
    private var handshake: TransferHandshake?
    private var work: Task<Void, Never>?

    var canRetry: Bool { offer != nil }
    var localNetworkDenied: Bool { networkError == .localNetworkDenied }
    var canOpenSettings: Bool { localNetworkDenied || networkError == .bonjourAuthorizationFailed }

    func scan(_ text: String, model: AppModel) {
        guard state == .scanning else { return }
        do {
            let offer = try TransferOffer(text)
            self.offer = offer
            connect(offer, model: model)
        } catch { message = error.localizedDescription; state = .failed }
    }

    func retry(model: AppModel) {
        guard state == .failed, let offer else { return }
        connect(offer, model: model)
    }

    func rescan() {
        guard state != .importing else { return }
        cancel()
        offer = nil; address = ""; message = nil; networkError = nil
        state = .scanning
    }

    private func connect(_ offer: TransferOffer, model: AppModel) {
        cancel()
        message = nil; networkError = nil
        do {
            let handshake = try TransferHandshake(offer: offer)
            let connection = TransferTCP(offer: offer)
            self.connection = connection; self.handshake = handshake
            address = offer.version == 2 ? "附近的 Mac · 点对点连接" : "\(offer.address!):\(offer.port!)"
            state = .connecting
            work = Task {
                do {
                    let ciphertext = try await withThrowingTaskGroup(of: Data.self) { group in
                        group.addTask {
                            try await connection.connect()
                            try await connection.sendFrame(handshake.hello)
                            try await connection.sendFrame(handshake.seal(Data(), kind: "hello"))
                            let confirmation = try await connection.receiveFrame(maximum: 4096)
                            let code = try handshake.confirmationCode(confirmation)
                            await self.waiting(code: code, connection: connection)
                            return try await connection.receiveFrame(maximum: TransferHandshake.maximumFrame)
                        }
                        group.addTask {
                            try await Task.sleep(nanoseconds: 180_000_000_000)
                            throw StoreError.invalid("连接或等待电脑超时，请确认两端 Wi-Fi 已开启、允许本地网络访问，并重新创建一次性传输。")
                        }
                        defer { group.cancelAll() }
                        guard let result = try await group.next() else { throw CancellationError() }
                        return result
                    }
                    try Task.checkCancellation()
                    guard self.connection === connection else { return }
                    let plaintext = try handshake.open(ciphertext, kind: "payload")
                    let payload = try JSONDecoder().decode(TransferPayload.self, from: plaintext)
                    preview = try model.previewImport(payload)
                    state = .preview
                } catch {
                    connection.cancel()
                    guard self.connection === connection, !Task.isCancelled else { return }
                    self.connection = nil; self.handshake = nil; self.code = nil
                    networkError = error as? TransferNetworkError
                    message = error.localizedDescription; state = .failed
                }
            }
        } catch { message = error.localizedDescription; state = .failed }
    }

    func confirm(model: AppModel, compared: Bool, allowLocalCredentials: Bool) {
        guard state == .preview, let preview, let handshake, let connection else { return }
        guard compared else { message = "请先核对手机与电脑的六位校验码并确认一致。"; return }
        guard preview.localCredentialHosts.isEmpty || allowLocalCredentials else {
            message = "请明确确认使用预览中列出的本机已有凭据。"; return
        }
        state = .importing; message = nil
        work = Task {
            do {
                let cleanupWarning = try model.importTransfer(preview)
                var warnings = cleanupWarning.map { [$0] } ?? []
                do {
                    let receipt = try handshake.seal(Data(#"{"status":"imported"}"#.utf8), kind: "receipt")
                    try await connection.sendFrame(receipt)
                } catch { warnings.append("本机导入成功，但电脑未收到成功回执：\(error.localizedDescription)") }
                guard self.connection === connection else { return }
                self.preview = nil; self.handshake = nil
                let result = "已新增 \(preview.newHosts.count) 台主机、\(preview.newCredentials.count) 项凭据。跳过本机已有的 \(preview.skippedHostCount) 台主机、\(preview.skippedCredentialCount) 项凭据。"
                message = ([result] + warnings).joined(separator: "\n")
                state = .finished
            } catch let failure as ImportCommitError {
                self.preview = nil; self.handshake = nil
                message = failure.localizedDescription; state = .finished
            } catch {
                guard self.connection === connection else { return }
                message = error.localizedDescription; state = .failed
            }
            connection.cancel()
        }
    }

    func cancel() {
        work?.cancel(); connection?.cancel()
        work = nil; connection = nil; handshake = nil; preview = nil; code = nil
    }

    func leaveForeground() {
        if state == .importing {
            connection?.cancel()
            return
        }
        guard state != .finished, state != .failed else { return }
        cancel()
        message = "已停止传输。请保持 Termfaro 在前台，并重新扫描电脑二维码。"
        state = .failed
    }

    private func waiting(code: String, connection: TransferTCP) {
        guard self.connection === connection, state == .connecting else { return }
        self.code = code; state = .waiting
    }
}

