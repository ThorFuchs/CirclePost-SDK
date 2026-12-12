// Circle Chat: the demo chat for iOS (S13). Local development only: talks to
// the local CirclePost provider on the Mac's loopback; no conformance claim.
import SwiftUI

@main
struct CircleChatApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        WindowGroup {
            CircleListView()
                .environmentObject(model)
                .environmentObject(model.carrier)
                .task { await model.start() }
        }
    }
}
