import RusamplCore
import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @Bindable var model: AppModel
    @FocusState private var searchFocused: Bool
    @State private var pickingFolder = false
    @State private var removing: String?
    /// Größe und Seitenleiste vor dem Mini-Fenster.
    @State private var fullSize = CGSize(width: 1180, height: 760)
    @State private var columns = NavigationSplitViewVisibility.all

    private func toggleMini() {
        guard let window = NSApp.keyWindow else { return }
        model.mini.toggle()
        // Sonst lösten Buchstaben unsichtbare Pads aus.
        if model.mini { model.kitsOpen = false }
        columns = model.mini ? .detailOnly : .all
        if model.mini { fullSize = window.contentLayoutRect.size }
        let size = model.mini ? CGSize(width: 460, height: 560) : fullSize
        // Erst nach dem Umbau, sonst hält die alte Mindestgröße das Fenster fest.
        DispatchQueue.main.async { window.setContentSize(size) }
    }

    var body: some View {
        NavigationSplitView(columnVisibility: $columns) {
            sidebar.navigationSplitViewColumnWidth(min: 160, ideal: 210, max: 400)
        } detail: {
            VStack(spacing: 0) {
                filterBar
                if let reference = model.similarTo {
                    Button("Ähnlich wie \(fileName(reference))", systemImage: "xmark") { model.showAll() }
                        .padding(.bottom, 4)
                }
                if let sample = model.selected {
                    DetailView(model: model, sample: sample).id(sample.path)
                }
                VSplitView {
                    list.frame(minHeight: 120).background(Theme.contentWash)
                    if model.kitsOpen && !model.mini { KitView(model: model).frame(minHeight: 140, idealHeight: 200) }
                }
                HStack {
                    Text(model.error ?? model.busy ?? "\(model.samples.count) Sample\(model.samples.count == 1 ? "" : "s")")
                        .foregroundStyle(model.error == nil ? Color.secondary : Color.red)
                    Spacer()
                }
                .font(.caption)
                .padding(6)
            }
        }
        // Der Fenstertitel steht schon im Dock und im Menü.
        .toolbar(removing: .title)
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
                navRow("Alle Samples", "waveform", on: !model.favoritesOnly && !model.duplicatesOnly && model.similarTo == nil && model.folder == nil) { model.showAll() }
                navRow("Favoriten", "star", on: model.favoritesOnly) { model.show(folder: model.folder, favorites: true) }
                navRow("Doppelte", "doc.on.doc", on: model.duplicatesOnly) { model.showDuplicates() }
                navRow("Kits", "square.grid.2x2", on: false, open: model.kitsOpen) { model.kitsOpen.toggle() }
            }
            Section("Ordner") {
                OutlineGroup(model.folders, children: \.children) { node in
                    navRow(fileName(node.id), "folder.fill", color: Theme.folder, on: model.folder == node.id) {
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
                Toggle("Auto-Play", isOn: $model.autoPlay).tint(Theme.accentFill)
                Button("Ordner hinzufügen", systemImage: "folder.badge.plus") { pickingFolder = true }
                SettingsLink { Label("Einstellungen", systemImage: "gearshape") }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
        }
    }

    /// Gewählt: ruhige Pille mit kurzem Akzentbalken, wie in rustyfiles.
    private func navRow(_ title: String, _ icon: String, color: Color = Theme.accent, on: Bool, open: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label {
                Text(title).foregroundStyle(open ? Theme.accent : Color.primary)
            } icon: {
                Image(systemName: icon).foregroundStyle(color)
            }
                .lineLimit(1)
                .padding(.vertical, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowBackground(
            Capsule().fill(on ? Theme.selection : .clear)
                .overlay(alignment: .leading) {
                    if on { Capsule().fill(Theme.accent).frame(width: 3).padding(.vertical, 7) }
                }
                .padding(.horizontal, 6))
        .accessibilityAddTraits(on || open ? .isSelected : [])
    }

    private var filterBar: some View {
        HStack {
            HStack {
                Image(systemName: "magnifyingglass").foregroundStyle(.tertiary)
                TextField("Suchen (Name, Tags, bpm:120, key:Am)", text: $model.query)
                    .focused($searchFocused)
                    .onKeyPress(.escape) {
                        model.stop()
                        model.query = ""
                        return .handled
                    }
            }
            .pill()
            // Mini-Fenster: nur die Suche; BPM und Tonart gehen dort über `bpm:` und `key:`.
            if !model.mini {
                TextField("Tag", text: $model.tag).pill().frame(width: 90)
                TextField("BPM von", text: $model.bpmMin).pill().frame(width: 90)
                TextField("bis", text: $model.bpmMax).pill().frame(width: 70)
                TextField("Tonart", text: $model.key).pill().frame(width: 80)
            }
            if model.mini && model.hasHiddenFilter {
                Button("Filter aus") { model.clearFilters() }
            }
            Button(model.mini ? "Groß" : "Mini-Fenster", systemImage: model.mini ? "arrow.up.left.and.arrow.down.right" : "pip") { toggleMini() }
                .labelStyle(.iconOnly)
                .help(model.mini ? "Zurück zum großen Fenster" : "Kleines Fenster immer im Vordergrund")
        }
        .padding(8)
    }

    @ViewBuilder private var list: some View {
        if model.samples.isEmpty && !model.loading {
            ContentUnavailableView {
                Text(model.searching ? "Nichts gefunden" : model.similarTo != nil ? "Noch nichts zum Vergleichen" : model.duplicatesOnly ? "Keine doppelten Dateien" : "Noch keine Samples")
            } description: {
                Text(model.searching ? "Suche kürzen oder Filter leeren." : model.similarTo != nil ? "Der Klang wird im Hintergrund erfasst (stumme Dateien nie). Gleich noch einmal versuchen." : model.duplicatesOnly ? "Jede Datei in der Library gibt es nur einmal." : "Wähle einen Ordner. Die Dateien bleiben, wo sie sind.")
            } actions: {
                if !model.filtered { Button("Ordner hinzufügen") { pickingFolder = true } }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Table(of: Sample.self, selection: $model.selection) {
                TableColumn("") { s in
                    Button { model.toggleFavorite(s) } label: { Image(systemName: s.favorite ? "star.fill" : "star") }
                        .buttonStyle(.plain)
                        .accessibilityLabel(s.favorite ? "Favorit entfernen" : "Als Favorit markieren")
                }
                .width(24)
                TableColumn("Name") { s in
                    HStack {
                        Image(systemName: "music.note").foregroundStyle(Theme.audio).accessibilityHidden(true)
                        Text(fileName(s.path) + (model.duplicatesOnly ? "  ·  " + (s.path as NSString).deletingLastPathComponent : "") + (s.missing ? " (fehlt)" : ""))
                            .strikethrough(s.missing)
                            .foregroundStyle(s.missing ? .secondary : .primary)
                    }
                    // Zeilenhöhe wie in rustyfiles.
                    .frame(height: 22)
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
            } rows: {
                // Aus dem Fenster gezogen wird die echte Datei abgelegt, etwa in eine DAW.
                ForEach(model.samples) { s in
                    TableRow(s).itemProvider { s.missing ? nil : NSItemProvider(object: URL(fileURLWithPath: s.path) as NSURL) }
                }
            }
            .alternatingRowBackgrounds(.disabled)
            .scrollContentBackground(.hidden)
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
