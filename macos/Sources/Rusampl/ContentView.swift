import RusamplCore
import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @Bindable var model: AppModel
    @FocusState private var searchFocused: Bool
    @State private var pickingFolder = false
    @State private var removing: String?

    var body: some View {
        NavigationSplitView {
            sidebar.navigationSplitViewColumnWidth(min: 160, ideal: 210, max: 400)
        } detail: {
            VStack(spacing: 0) {
                filterBar
                if let sample = model.selected {
                    DetailView(model: model, sample: sample).id(sample.path)
                }
                VSplitView {
                    list.frame(minHeight: 120)
                    if model.kitsOpen { KitView(model: model).frame(minHeight: 160, idealHeight: 260) }
                }
                HStack {
                    Text(model.error ?? model.busy ?? "\(model.samples.count) Samples")
                        .foregroundStyle(model.error == nil ? Color.secondary : Color.red)
                    Spacer()
                }
                .font(.caption)
                .padding(6)
            }
        }
        .fileImporter(isPresented: $pickingFolder, allowedContentTypes: [.folder]) { result in
            if case .success(let url) = result { model.addFolder(url.path) }
        }
        .confirmationDialog(
            "Library-Ordner „\(removing.map(fileName) ?? "")“ entfernen?",
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { path in
            Button("Entfernen", role: .destructive) { model.removeFolder(path) }
        } message: { _ in
            Text("Die Dateien bleiben auf der Platte. Samples in Kits, Favoriten und Samples mit eigenen Tags bleiben als „fehlend“ stehen. Alle anderen entfernt rusampl aus der Library, samt manuell gesetzter BPM und Tonart.")
        }
        .background {
            // Unsichtbare Knöpfe tragen die Tastenkürzel.
            Group {
                Button("Suchen") { searchFocused = true }.keyboardShortcut("f")
                Button("Favorit") { if let s = model.selected { model.toggleFavorite(s) } }.keyboardShortcut("d")
            }
            .opacity(0)
            .accessibilityHidden(true)
        }
        .onExitCommand { model.stop() }
    }

    private var sidebar: some View {
        List {
            Section {
                navRow("Alle Samples", "waveform", on: !model.favoritesOnly && model.folder == nil) { model.showAll() }
                navRow("Favoriten", "star", on: model.favoritesOnly) { model.show(folder: model.folder, favorites: true) }
                navRow("Kits", "square.grid.2x2", on: model.kitsOpen) { model.kitsOpen.toggle() }
            }
            Section("Ordner") {
                OutlineGroup(model.folders, children: \.children) { node in
                    navRow(fileName(node.id), "folder", on: model.folder == node.id) {
                        model.show(folder: model.folder == node.id ? nil : node.id, favorites: model.favoritesOnly)
                    }
                    .help(node.id)
                    .contextMenu {
                        if node.isRoot { Button("Aus der Library entfernen …", role: .destructive) { removing = node.id } }
                    }
                    .accessibilityAction(named: "Aus der Library entfernen") { if node.isRoot { removing = node.id } }
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            VStack(alignment: .leading) {
                Toggle("Auto-Play", isOn: $model.autoPlay)
                Button("Ordner hinzufügen", systemImage: "folder.badge.plus") { pickingFolder = true }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
        }
    }

    private func navRow(_ title: String, _ icon: String, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon)
                .fontWeight(on ? .semibold : .regular)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowBackground(on ? Color.accentColor.opacity(0.2) : nil)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private var filterBar: some View {
        HStack {
            TextField("Suchen (Name, Pfad, Tags)", text: $model.query)
                .focused($searchFocused)
                .onKeyPress(.escape) {
                    model.stop()
                    model.query = ""
                    return .handled
                }
            TextField("Tag", text: $model.tag).frame(width: 90)
            TextField("BPM von", text: $model.bpmMin).frame(width: 80)
            TextField("bis", text: $model.bpmMax).frame(width: 60)
            TextField("Tonart", text: $model.key).frame(width: 70)
        }
        .textFieldStyle(.roundedBorder)
        .padding(8)
    }

    @ViewBuilder private var list: some View {
        if model.samples.isEmpty && !model.loading {
            ContentUnavailableView {
                Text(model.filtered ? "Nichts gefunden" : "Noch keine Samples")
            } description: {
                Text(model.filtered ? "Suche kürzen oder Filter leeren." : "Wähle einen Ordner. Die Dateien bleiben, wo sie sind.")
            } actions: {
                if !model.filtered { Button("Ordner hinzufügen") { pickingFolder = true } }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Table(model.samples, selection: $model.selection) {
                TableColumn("") { s in
                    Button { model.toggleFavorite(s) } label: { Image(systemName: s.favorite ? "star.fill" : "star") }
                        .buttonStyle(.plain)
                        .accessibilityLabel(s.favorite ? "Favorit entfernen" : "Als Favorit markieren")
                }
                .width(24)
                TableColumn("Name") { s in
                    Text(fileName(s.path) + (s.missing ? " (fehlt)" : ""))
                        .strikethrough(s.missing)
                        .foregroundStyle(s.missing ? .secondary : .primary)
                        .help(s.path)
                }
                TableColumn("Tags") { s in Text(s.tags.joined(separator: ", ")).foregroundStyle(.secondary) }
                    .width(ideal: 120)
                TableColumn("BPM, Tonart") { s in Text(info(s)).foregroundStyle(.secondary) }
                    .width(ideal: 100)
                TableColumn("Dauer") { s in
                    Text(s.durationMs.map { String(format: "%.1f s", Double($0) / 1000) } ?? "").foregroundStyle(.secondary)
                }
                .width(60)
            }
            .onKeyPress(keys: [.space, .return]) { _ in
                model.play()
                return .handled
            }
            .onKeyPress(characters: .alphanumerics) { press in
                press.modifiers.isEmpty && model.tapKey(press.characters) ? .handled : .ignored
            }
        }
    }

    /// Manuell gesetzte Werte tragen einen Stern.
    private func info(_ s: Sample) -> String {
        [s.bpm.map { bpmText($0) + (s.bpmManual ? "*" : "") }, s.key.map { $0 + (s.keyManual ? "*" : "") }]
            .compactMap { $0 }
            .joined(separator: ", ")
    }
}
