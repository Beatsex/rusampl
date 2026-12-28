import RusamplCore
import SwiftUI
import UniformTypeIdentifiers

/// Dieselben Einstellungen wie in der Windows-App.
struct SettingsView: View {
    @Bindable var model: AppModel
    @State private var picking = false

    var body: some View {
        Form {
            Section("Vorhören") {
                Toggle("Auto-Play beim Durchgehen", isOn: $model.autoPlay)
            }
            Section("Export") {
                HStack {
                    TextField("Zielordner", text: $model.exportDest)
                    Button("…") { picking = true }.accessibilityLabel("Zielordner wählen")
                }
                Picker("Format", selection: $model.exportFormat) {
                    ForEach(exportFormats, id: \.0) { Text($0.0).tag($0.0) }
                }
                Toggle("Auf -1 dBFS normalisieren", isOn: $model.normalize)
                TextField("Vorlage global", text: $model.globalTemplate, prompt: Text("{name}"))
                    .onSubmit { model.saveGlobalTemplate() }
                Text("Platzhalter: {name}, {kategorie}, {nummer}, {bpm}, {tonart}").font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .onDisappear { model.saveGlobalTemplate() }
        .fileImporter(isPresented: $picking, allowedContentTypes: [.folder]) { result in
            if case .success(let url) = result { model.exportDest = url.path }
        }
    }
}
