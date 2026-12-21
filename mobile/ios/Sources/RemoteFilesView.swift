import SwiftUI
import UniformTypeIdentifiers

struct RemoteFilesView: View {
    @EnvironmentObject private var model: AppModel
    @ObservedObject var client: SSHClient
    @State private var path = "."
    @State private var entries: [RemoteFileEntry] = []
    @State private var busy = false
    @State private var error: String?
    @State private var importing = false
    @State private var share: SharedFile?
    @State private var shareDirectory: URL?
    @State private var work: Task<Void, Never>?

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                Button { if path != "/" { path += path.hasSuffix("/") ? ".." : "/.." }; load() } label: {
                    Image(systemName: "arrow.up").frame(width: 44, height: 44).contentShape(Rectangle())
                }.accessibilityLabel("上一级")
                TextField("远程路径", text: $path).textInputAutocapitalization(.never).autocorrectionDisabled()
                    .submitLabel(.go).onSubmit { load() }
                    .font(.system(.subheadline, design: .monospaced))
                    .padding(.horizontal, 10).frame(height: 44)
                    .background(MobileStyle.panel, in: RoundedRectangle(cornerRadius: 10))
                    .overlay { RoundedRectangle(cornerRadius: 10).stroke(MobileStyle.border, lineWidth: 1) }
                Button { load() } label: {
                    Image(systemName: "arrow.clockwise").frame(width: 44, height: 44).contentShape(Rectangle())
                }.accessibilityLabel("刷新")
                Button { importing = true } label: {
                    Image(systemName: "square.and.arrow.up").frame(width: 44, height: 44).contentShape(Rectangle())
                }.accessibilityLabel("上传文件")
            }
            .font(.subheadline.weight(.medium)).buttonStyle(.plain)
            .padding(.horizontal, 8).padding(.top, 8)
            .disabled(busy || client.state != "connected")
            Label("上传不会覆盖远程同名文件。", systemImage: "checkmark.shield")
                .font(.caption2).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16).padding(.top, 7).padding(.bottom, 10)
            if busy && !entries.isEmpty {
                LighthouseLoader(label: "正在处理远程文件…").font(.caption).padding(.bottom, 8)
            }
            if entries.isEmpty {
                VStack(spacing: 12) {
                    Spacer()
                    if busy {
                        LighthouseLoader(label: "正在处理远程文件…")
                    } else if client.state != "connected" {
                        MobileIcon(systemName: "network", color: .secondary)
                        Text("SSH 尚未连接").font(.headline)
                        Text("连接成功后可浏览远程文件。").font(.subheadline).foregroundStyle(.secondary)
                    } else if error == nil {
                        MobileIcon(systemName: "folder", color: MobileStyle.accent)
                        Text("此目录为空").font(.headline)
                        Text("可使用右上角按钮上传文件。").font(.subheadline).foregroundStyle(.secondary)
                    } else {
                        MobileIcon(systemName: "exclamationmark.triangle", color: .orange)
                        Text("暂时无法显示文件").font(.headline)
                    }
                    Spacer()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity).padding(24)
            } else {
                List(entries) { entry in
                    Button {
                        if entry.isDirectory { path = entry.path; load() }
                        else { download(entry) }
                    } label: {
                        HStack(spacing: 12) {
                            MobileIcon(systemName: entry.isDirectory ? "folder.fill" : "doc", color: entry.isDirectory ? MobileStyle.accent : .secondary)
                            VStack(alignment: .leading, spacing: 4) {
                                Text(entry.name).font(.subheadline.weight(.medium)).foregroundStyle(.primary)
                                    .lineLimit(2).truncationMode(.middle)
                                HStack(spacing: 8) {
                                    if !entry.isDirectory {
                                        Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: entry.size), countStyle: .file))
                                    } else { Text("文件夹") }
                                    if entry.isSymlink { Label("符号链接", systemImage: "link") }
                                }.font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 4)
                            Image(systemName: entry.isDirectory ? "chevron.right" : "square.and.arrow.down")
                                .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 44).padding(.vertical, 3).contentShape(Rectangle())
                    }.disabled(busy)
                    .listRowBackground(MobileStyle.panel)
                }.listStyle(.insetGrouped).scrollContentBackground(.hidden)
            }
            if !entries.isEmpty && client.state != "connected" {
                Label("SSH 尚未连接，重新连接后可继续浏览。", systemImage: "network")
                    .font(.caption).foregroundStyle(.secondary).padding(12)
            }
            if let error {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.red)
                    Text(error).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                }
                .font(.caption).padding(12).background(Color.red.opacity(0.08))
            }
        }
        .background(MobileStyle.canvas).tint(MobileStyle.accent)
        .task { if client.state == "connected" { load() } }
        .onChange(of: client.state) { state in if state == "connected" { load() } }
        .onDisappear { work?.cancel(); cleanupShare() }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.data], allowsMultipleSelection: false) { result in
            do {
                let urls = try result.get()
                guard let url = urls.first else { throw StoreError.invalid("没有选择文件。") }
                upload(url)
            } catch { self.error = error.localizedDescription }
        }
        .sheet(item: $share, onDismiss: cleanupShare) { ShareSheet(url: $0.url) }
    }

    private func load() {
        guard !busy, client.state == "connected" else { return }
        busy = true; error = nil; entries = []
        let requested = path
        work = Task {
            defer { busy = false; work = nil }
            do {
                let result = try await client.list(path: requested)
                try Task.checkCancellation()
                entries = result
            }
            catch { self.error = error.localizedDescription }
        }
    }

    private func download(_ entry: RemoteFileEntry) {
        guard !busy else { return }
        busy = true; error = nil
        work = Task {
            defer { busy = false; work = nil }
            var directory: URL?
            do {
                guard !entry.name.isEmpty, entry.name != ".", entry.name != "..", !entry.name.contains("/"), !entry.name.contains("\0") else {
                    throw StoreError.invalid("服务器返回了无效的文件名。")
                }
                let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false,
                                                        attributes: [.posixPermissions: 0o700, .protectionKey: FileProtectionType.complete])
                directory = folder
                let destination = folder.appendingPathComponent(entry.name)
                try await client.download(path: entry.path, to: destination)
                try Task.checkCancellation()
                try FileManager.default.setAttributes([.posixPermissions: 0o600, .protectionKey: FileProtectionType.complete], ofItemAtPath: destination.path)
                shareDirectory = folder
                share = SharedFile(url: destination)
            } catch {
                if let directory {
                    do { try FileManager.default.removeItem(at: directory) }
                    catch let cleanup {
                        let diagnostic = "\(error.localizedDescription)；下载文件清理失败：\(cleanup.localizedDescription)"
                        self.error = diagnostic; model.error = diagnostic
                        return
                    }
                }
                self.error = error.localizedDescription
            }
        }
    }

    private func upload(_ url: URL) {
        guard !busy else { return }
        busy = true; error = nil
        let remote = path == "/" ? "/\(url.lastPathComponent)" : "\(path)/\(url.lastPathComponent)"
        work = Task {
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() }; busy = false; work = nil }
            do {
                try await client.upload(from: url, to: remote)
                try Task.checkCancellation()
                let result = try await client.list(path: path)
                try Task.checkCancellation()
                entries = result
            }
            catch { self.error = error.localizedDescription }
        }
    }

    private func cleanupShare() {
        guard let directory = shareDirectory else { return }
        do { try FileManager.default.removeItem(at: directory); shareDirectory = nil }
        catch {
            let diagnostic = "下载文件清理失败：\(error.localizedDescription)"
            self.error = diagnostic; model.error = diagnostic
        }
    }
}

private struct SharedFile: Identifiable { let id = UUID(); let url: URL }
private struct ShareSheet: UIViewControllerRepresentable {
    let url: URL
    func makeUIViewController(context: Context) -> UIActivityViewController { UIActivityViewController(activityItems: [url], applicationActivities: nil) }
    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}
