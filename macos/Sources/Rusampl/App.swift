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
                    .frame(minWidth: model.mini ? 420 : 720, minHeight: model.mini ? 420 : 520)
                    // Dunkel wie die Windows-App; die Wellenfarben sind dafür gewählt.
                    .preferredColorScheme(.dark)
                    .tint(Theme.accent)
                    // Eine durchscheinende Fläche fürs ganze Fenster, darüber der Farbschleier von rustyfiles.
                    .containerBackground(for: .window) {
                        Rectangle().fill(.ultraThinMaterial).overlay(Theme.windowWash)
                    }
                    .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
                    .task {
                        model.start()
                        // `-addFolder <Pfad>` und `-showDetail YES` beim Start, für den Screenshot in der CI.
                        if let folder = UserDefaults.standard.string(forKey: "addFolder") { model.addFolder(folder) }
                        if UserDefaults.standard.bool(forKey: "showDetail") {
                            try? await Task.sleep(for: .seconds(8))
                            model.selection = model.samples.first?.path
                            model.kitsOpen = true
                        }
                    }
            } else {
                Text(failure ?? "").padding()
            }
        }
        .defaultSize(width: 1180, height: 760)
        .windowLevel(model?.mini == true ? .floating : .normal)
        // Menüpunkt und Cmd+, bringt macOS mit.
        Settings {
            if let model { SettingsView(model: model).preferredColorScheme(.dark).tint(Theme.accent) }
        }
    }
}
