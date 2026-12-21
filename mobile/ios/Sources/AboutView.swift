import SwiftUI

struct AboutView: View {
    @Environment(\.dismiss) private var dismiss
    private let licenses = ["SwiftTerm", "libssh2", "OpenSSL"]

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    MobileCard {
                        HStack(spacing: 14) {
                            LighthouseLoader(label: "Termfaro", animates: false)
                                .scaleEffect(1.5).frame(width: 52, height: 52).accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 4) {
                                Text("Termfaro").font(.title2.bold())
                                Text("SSH 终端与文件传输").font(.subheadline).foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 0)
                        }
                        Text("版本 \(Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as! String)")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                    MobileCard {
                        Text("隐私与安全").font(.headline)
                        privacyRow("lock.shield", "本机加密", "主机和凭据使用本机设备密钥加密保存。")
                        Divider()
                        privacyRow("key", "密钥留在设备", "设备密钥不会加入备份。")
                        Divider()
                        privacyRow("checkmark.shield", "验证码不保存", "OTP 只用于当前认证。")
                    }
                    MobileCard {
                        Text("开源许可").font(.headline)
                        ForEach(licenses, id: \.self) { name in
                            NavigationLink {
                                LicenseView(name: name)
                            } label: {
                                HStack {
                                    Text(name).foregroundStyle(.primary)
                                    Spacer()
                                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                                }.frame(minHeight: 44).contentShape(Rectangle())
                            }.buttonStyle(.plain)
                            if name != licenses.last { Divider() }
                        }
                    }
                }.padding(16).frame(maxWidth: 620).frame(maxWidth: .infinity)
            }
            .background(MobileStyle.canvas)
            .navigationTitle("关于").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("完成") { dismiss() } } }
        }
    }

    private func privacyRow(_ icon: String, _ title: String, _ message: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            MobileIcon(systemName: icon)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.subheadline.weight(.medium))
                Text(message).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct LicenseView: View {
    let name: String
    @State private var text = ""

    var body: some View {
        ScrollView {
            Text(text).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading).padding(16)
        }
        .background(MobileStyle.canvas)
        .navigationTitle(name).navigationBarTitleDisplayMode(.inline)
        .task {
            do {
                guard let url = Bundle.main.url(forResource: name, withExtension: "txt") else { throw StoreError.invalid("许可文件未打包：\(name)") }
                text = try String(contentsOf: url, encoding: .utf8)
            } catch { text = error.localizedDescription }
        }
    }
}
