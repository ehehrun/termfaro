import AVFoundation
import SwiftUI

struct QRScanner: UIViewControllerRepresentable {
    let scanned: (String) -> Void
    let failed: (String) -> Void
    func makeUIViewController(context: Context) -> ScannerController {
        let controller = ScannerController()
        controller.scanned = scanned; controller.failed = failed
        return controller
    }
    func updateUIViewController(_ controller: ScannerController, context: Context) {}
    static func dismantleUIViewController(_ controller: ScannerController, coordinator: ()) { controller.stop() }
}

final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var scanned: ((String) -> Void)?
    var failed: ((String) -> Void)?
    private let capture = AVCaptureSession()
    private let queue = DispatchQueue(label: "vip.kodify.termfaro.qr-camera")
    private var preview: AVCaptureVideoPreviewLayer?
    private var stopped = false
    private var delivered = false
    private var runtimeError: NSObjectProtocol?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        runtimeError = NotificationCenter.default.addObserver(forName: AVCaptureSession.runtimeErrorNotification,
                                                             object: capture, queue: .main) { [weak self] notification in
            guard let self else { return }
            let error = notification.userInfo?[AVCaptureSessionErrorKey] as? NSError
            failed?(error?.localizedDescription ?? "二维码相机运行失败。")
            stop()
        }
        Task {
            let granted = await AVCaptureDevice.requestAccess(for: .video)
            guard granted else { failed?("相机权限未开启，请在系统设置中允许 Termfaro 使用相机。"); return }
            configure()
        }
    }

    private func configure() {
        queue.async { [self] in
            guard !stopped else { return }
            do {
                guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back) else {
                    throw StoreError.invalid("此设备没有可用的后置相机。")
                }
                let input = try AVCaptureDeviceInput(device: device)
                let output = AVCaptureMetadataOutput()
                capture.beginConfiguration()
                guard capture.canAddInput(input), capture.canAddOutput(output) else {
                    capture.commitConfiguration(); throw StoreError.invalid("无法配置二维码相机。")
                }
                capture.addInput(input); capture.addOutput(output)
                guard output.availableMetadataObjectTypes.contains(.qr) else {
                    capture.commitConfiguration(); throw StoreError.invalid("此相机不支持二维码识别。")
                }
                output.metadataObjectTypes = [.qr]
                output.setMetadataObjectsDelegate(self, queue: .main)
                capture.commitConfiguration()
                DispatchQueue.main.async { [self] in
                    let layer = AVCaptureVideoPreviewLayer(session: capture)
                    layer.videoGravity = .resizeAspectFill; layer.frame = view.bounds
                    view.layer.addSublayer(layer); preview = layer
                }
                capture.startRunning()
            } catch { DispatchQueue.main.async { [self] in failed?(error.localizedDescription) } }
        }
    }

    override func viewDidLayoutSubviews() { super.viewDidLayoutSubviews(); preview?.frame = view.bounds }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput metadataObjects: [AVMetadataObject], from connection: AVCaptureConnection) {
        guard !delivered, let code = metadataObjects.compactMap({ $0 as? AVMetadataMachineReadableCodeObject }).first,
              code.type == .qr, let value = code.stringValue else { return }
        delivered = true; scanned?(value); stop()
    }

    func stop() { queue.async { [self] in stopped = true; capture.stopRunning() } }
    deinit { if let runtimeError { NotificationCenter.default.removeObserver(runtimeError) } }
}
