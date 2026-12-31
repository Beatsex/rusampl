import RusamplCore
import SwiftUI
import UniformTypeIdentifiers

/// Kits, Kategorien, Pads und Export.
struct KitView: View {
    @Bindable var model: AppModel
    @State private var newKit = ""
    @State private var newCategory = ""
    @State private var category = ""
    @State private var picking: Picking?
    @State private var exportOpen = false

    private enum Picking { case cover, dest }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                kitRow
                HStack {
                    Picker("Neue Pads in", selection: $category) {
                        ForEach(model.categories, id: \.self) { Text($0).tag($0) }
                    }
                    .fixedSize()
                    Button("+ Sample") { model.addPad(category: category) }
                    TextField("Neue Kategorie ⏎", text: $newCategory).frame(width: 140).onSubmit {
                        model.addCategory(newCategory)
                        newCategory = ""
                    }
                }
                exportRow
                if exportOpen { optionsRow }
                if let folder = model.exportFolder {
                    Text(model.exportResult).foregroundStyle(.secondary)
                        .onDrag { NSItemProvider(object: URL(fileURLWithPath: folder, isDirectory: true) as NSURL) }
                        .help("Ordner in die DAW ziehen")
                } else if !model.exportResult.isEmpty {
                    Text(model.exportResult).foregroundStyle(.secondary)
                }
                HStack(alignment: .top) { cover }
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), alignment: .top)], alignment: .leading) {
                    ForEach(Array(model.pads.enumerated()), id: \.element.id) { i, pad in padView(i, pad) }
                }
                // Pads auch per Taste, wenn der Fokus auf einem liegt; nicht über den Textfeldern.
                .onKeyPress(characters: .alphanumerics) { press in
                    press.modifiers.isEmpty && model.tapKey(press.characters) ? .handled : .ignored
                }
            }
            .textFieldStyle(.roundedBorder)
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .onChange(of: model.categories, initial: true) {
            if !model.categories.contains(category) { category = model.categories.first ?? "" }
        }
        .fileImporter(
            isPresented: Binding(get: { picking != nil }, set: { if !$0 { picking = nil } }),
            allowedContentTypes: picking == .cover ? [.png, .jpeg, .webP] : [.folder]
        ) { result in
            // `picking` ist hier schon zurückgesetzt; die Art steht im Ergebnis.
            guard case .success(let url) = result else { return }
            if url.hasDirectoryPath { model.exportDest = url.path } else { model.setCover(url.path) }
        }
    }

    private var kitRow: some View {
        HStack {
            Picker("Kit", selection: Binding(get: { model.kit }, set: { if let id = $0 { model.selectKit(id) } })) {
                ForEach(model.kits) { Text($0.name).tag(Int64?.some($0.id)) }
            }
            .fixedSize()
            TextField("Kit umbenennen ⏎", text: $model.kitName).frame(width: 150).onSubmit { model.renameKit() }
            TextField("Neues Kit ⏎", text: $newKit).frame(width: 130).onSubmit {
                model.createKit(newKit)
                newKit = ""
            }
            Button("Cover …") { picking = .cover }.disabled(model.kit == nil)
        }
    }

    private var exportRow: some View {
        HStack {
            Button("Exportieren") {
                // Ohne Ziel gleich dort aufklappen, wo man es einträgt.
                if model.exportDest.isEmpty { exportOpen = true }
                model.export()
            }
            .buttonStyle(.borderedProminent)
            .tint(Theme.accentFill)
            Button("Optionen", systemImage: exportOpen ? "chevron.down" : "chevron.right") { exportOpen.toggle() }
                .accessibilityValue(exportOpen ? "offen" : "zu")
            if !exportOpen {
                Text("\(model.exportDest.isEmpty ? "kein Zielordner" : fileName(model.exportDest)) · \(model.exportFormat)\(model.normalize ? " · -1 dBFS" : "")")
                    .foregroundStyle(.secondary).lineLimit(1)
            }
        }
    }

    /// Selten gebraucht; die globale Vorlage steht in den Einstellungen.
    @ViewBuilder private var optionsRow: some View {
        HStack {
            TextField("Zielordner", text: $model.exportDest).frame(minWidth: 100)
            Button("…") { picking = .dest }.accessibilityLabel("Zielordner wählen")
            Picker("Format", selection: $model.exportFormat) {
                ForEach(exportFormats, id: \.0) { Text($0.0).tag($0.0) }
            }
            .frame(width: 150)
        }
        HStack {
            Toggle("-1 dBFS", isOn: $model.normalize).tint(Theme.accentFill)
            TextField("Vorlage Kit", text: $model.template).frame(width: 140).onSubmit { model.saveTemplates() }
        }
    }

    @ViewBuilder private var cover: some View {
        if let path = model.cover {
            if let image = NSImage(contentsOfFile: path) {
                Image(nsImage: image).resizable().scaledToFill().frame(width: 96, height: 96).clipShape(.rect(cornerRadius: 8)).help(path)
            } else {
                Text("Bild fehlt").foregroundStyle(.red)
            }
            Button("Cover entfernen", systemImage: "xmark") { model.setCover(nil) }.labelStyle(.iconOnly)
        }
    }

    private func padView(_ i: Int, _ pad: Pad) -> some View {
        let letter = i < padKeys.count ? String(Array(padKeys)[i]).uppercased() + "  " : ""
        return VStack(alignment: .leading, spacing: 4) {
            Button { model.tap(pad) } label: {
                Text(letter + fileName(pad.path) + (pad.missing ? " (fehlt)" : "")).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
            }
            .controlSize(.large)
            .help(pad.path)
            HStack {
                Picker("Kategorie", selection: Binding(get: { pad.category }, set: { new in model.update(pad) { $0.category = new } })) {
                    ForEach(model.categories, id: \.self) { Text($0).tag($0) }
                }
                .labelsHidden()
                Button("Aus dem Kit entfernen", systemImage: "xmark") { model.removePad(pad) }.labelStyle(.iconOnly)
            }
            Stepper("Start \(Int((pad.start * 100).rounded())) %") {
                model.update(pad) { $0.start = min($0.start + 0.05, $0.end) }
            } onDecrement: {
                model.update(pad) { $0.start -= 0.05 }
            }
            Stepper("Ende \(Int((pad.end * 100).rounded())) %") {
                model.update(pad) { $0.end += 0.05 }
            } onDecrement: {
                model.update(pad) { $0.end -= 0.05 }
            }
            Stepper("Gain \(gainToDb(pad.gain), specifier: "%.1f") dB") {
                model.update(pad) { $0.gain = dbToGain(min(gainToDb($0.gain) + 1, gainMax)) }
            } onDecrement: {
                model.update(pad) { $0.gain = dbToGain(max(gainToDb($0.gain) - 1, gainMin)) }
            }
        }
        .padding(8)
        .background(Theme.tile, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.border))
        .overlay { if pad.missing { RoundedRectangle(cornerRadius: 10).stroke(.red) } }
    }
}
