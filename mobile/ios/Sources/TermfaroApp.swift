import SwiftUI

@main
struct TermfaroApp: App {
    @StateObject private var model = AppModel()
    var body: some Scene {
        WindowGroup { ContentView().environmentObject(model).tint(MobileStyle.accent) }
    }
}
