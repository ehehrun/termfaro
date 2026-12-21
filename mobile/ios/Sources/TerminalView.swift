import SwiftUI
import SwiftTerm

struct TerminalSurface: UIViewRepresentable {
    @ObservedObject var client: SSHClient

    func makeCoordinator() -> Coordinator { Coordinator(client: client) }

    func makeUIView(context: Context) -> SwiftTerm.TerminalView {
        let view = SwiftTerm.TerminalView(frame: .zero, font: .monospacedSystemFont(ofSize: 14, weight: .regular))
        view.terminalDelegate = context.coordinator
        client.onOutput = { [weak view] bytes in view?.feed(byteArray: Array(bytes)[...]) }
        context.coordinator.view = view
        return view
    }

    func updateUIView(_ view: SwiftTerm.TerminalView, context: Context) {
        let traits = UITraitCollection(userInterfaceStyle: context.environment.colorScheme == .dark ? .dark : .light)
        let foreground = UIColor.label.resolvedColor(with: traits)
        let background = UIColor.systemBackground.resolvedColor(with: traits)
        if view.nativeForegroundColor != foreground { view.nativeForegroundColor = foreground }
        if view.nativeBackgroundColor != background { view.nativeBackgroundColor = background }
        if view.caretColor != foreground { view.caretColor = foreground }
    }

    static func dismantleUIView(_ view: SwiftTerm.TerminalView, coordinator: Coordinator) {
        coordinator.client.onOutput = nil
        view.terminalDelegate = nil
    }

    @MainActor final class Coordinator: NSObject, @preconcurrency TerminalViewDelegate {
        let client: SSHClient
        weak var view: SwiftTerm.TerminalView?
        init(client: SSHClient) { self.client = client }
        func send(source: SwiftTerm.TerminalView, data: ArraySlice<UInt8>) { client.input(Data(data)) }
        func sizeChanged(source: SwiftTerm.TerminalView, newCols: Int, newRows: Int) { client.resize(cols: newCols, rows: newRows) }
        func setTerminalTitle(source: SwiftTerm.TerminalView, title: String) {}
        func hostCurrentDirectoryUpdate(source: SwiftTerm.TerminalView, directory: String?) {}
        func scrolled(source: SwiftTerm.TerminalView, position: Double) {}
        func requestOpenLink(source: SwiftTerm.TerminalView, link: String, params: [String: String]) {
            guard let url = URL(string: link), url.scheme == "https" || url.scheme == "http" else { return }
            UIApplication.shared.open(url)
        }
        func bell(source: SwiftTerm.TerminalView) {}
        func clipboardCopy(source: SwiftTerm.TerminalView, content: Data) {}
        func clipboardRead(source: SwiftTerm.TerminalView) -> Data? { nil }
        func iTermContent(source: SwiftTerm.TerminalView, content: ArraySlice<UInt8>) {}
        func rangeChanged(source: SwiftTerm.TerminalView, startY: Int, endY: Int) {}
    }
}
