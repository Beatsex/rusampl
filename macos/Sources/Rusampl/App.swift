import RusamplCore
import SwiftUI

@main
struct RusamplApp: App {
    @State private var model: AppModel?
    private let failure: String?

    init() {
        do {
            // Dieselbe Datenbank wie die GPUI- und die Tauri-App.
            let support = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            let library = try Library(dbPath: support.appendingPathComponent("app.rusampl/library.db").path)
            _model = State(initialValue: AppModel(library: library))
            failure = nil
        } catch {
            failure = error.localizedDescription
        }
        // Ohne Bundle (swift run) käme das Fenster sonst nicht nach vorn.
        NSApplication.shared.setActivationPolicy(.regular)
    }

    var body: some Scene {
        WindowGroup("rusampl") {
            if let model {
                ContentView(model: model)
                    .frame(minWidth: 720, minHeight: 520)
                    .task {
                        model.start()
                        // `-addFolder <Pfad>` beim Start, für den Screenshot in der CI.
                        if let folder = UserDefaults.standard.string(forKey: "addFolder") { model.addFolder(folder) }
                    }
            } else {
                Text(failure ?? "").padding()
            }
        }
        .defaultSize(width: 1180, height: 760)
    }
}
