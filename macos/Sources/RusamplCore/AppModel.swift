import Foundation
import Observation

extension Sample: Identifiable { public var id: String { path } }
extension Kit: Identifiable {}
extension Pad: Identifiable {}

public let exportFormats: [(String, ExportFormat)] = [
    ("WAV 24", .wav24), ("WAV 16", .wav16), ("WAV 32f", .wav32f), ("FLAC", .flac), ("Original", .original),
]

private final class Listener: ChangeListener {
    let action: @Sendable () -> Void
    init(_ action: @escaping @Sendable () -> Void) { self.action = action }
    func changed() { action() }
}

/// Zustand der Oberfläche. Alles aus dem Kern, was liest oder schreibt, läuft abseits des Hauptthreads.
@Observable @MainActor
public final class AppModel {
    public let library: Library

    public var query = "" { didSet { if query != oldValue { reload(debounce: true) } } }
    public var tag = "" { didSet { if tag != oldValue { reload(debounce: true) } } }
    public var bpmMin = "" { didSet { if bpmMin != oldValue { reload(debounce: true) } } }
    public var bpmMax = "" { didSet { if bpmMax != oldValue { reload(debounce: true) } } }
    public var key = "" { didSet { if key != oldValue { reload(debounce: true) } } }
    public private(set) var favoritesOnly = false
    public private(set) var duplicatesOnly = false
    /// Bezugssample von „Klingt ähnlich“.
    public private(set) var similarTo: String?
    public private(set) var folder: String?
    /// Kleines Fenster immer im Vordergrund.
    public var mini = false
    /// Tempo und Tonart des eigenen Tracks fürs Vorhören; leer: wie die Datei.
    public var trackBpm = ""
    public var trackKey = ""
    public var autoPlay = true { didSet { if autoPlay != oldValue { save("auto_play", autoPlay ? "1" : "0") } } }
    public var exportDest = "" { didSet { if exportDest != oldValue { save("export_dest", exportDest) } } }
    /// Beschriftung aus `exportFormats`; dieselbe wie in der Windows-App.
    public var exportFormat = exportFormats[0].0 { didSet { if exportFormat != oldValue { save("export_format", exportFormat) } } }
    public var normalize = false { didSet { if normalize != oldValue { save("export_normalize", normalize ? "1" : "0") } } }

    public private(set) var samples: [Sample] = []
    public private(set) var loading = true
    public private(set) var folders: [FolderNode] = []
    public var error: String?
    public private(set) var busy: String?

    public var selection: String? { didSet { if selection != oldValue { selectionChanged() } } }
    /// Trim (Anteil der Datei) und Gain gelten nur fürs Vorhören.
    public var trimStart: Float = 0
    public var trimEnd: Float = 1
    public var gainDb: Float = 0
    public private(set) var peaks: [Peak] = []

    public var kitsOpen = false { didSet { if kitsOpen { kitJob { _ in nil } } } }
    public private(set) var kits: [Kit] = []
    public private(set) var kit: Int64?
    public private(set) var pads: [Pad] = []
    public private(set) var categories: [String] = []
    public private(set) var cover: String?
    public var kitName = ""
    public var template = ""
    public var globalTemplate = ""
    public private(set) var exportResult = ""
    /// Ordner des letzten Exports, zum Ziehen in eine DAW.
    public private(set) var exportFolder: String?

    @ObservationIgnored private var listTask: Task<Void, Never>?
    @ObservationIgnored private var peakTask: Task<Void, Never>?
    // shortcut: ohne Obergrenze je Sitzung (~16 KB je angesehenem Sample); LRU, wenn das stört.
    @ObservationIgnored private var peakCache: [String: [Peak]] = [:]
    /// Nacheinander, damit schnelle Klicks in Reihenfolge ankommen und kein altes Lesen ein Schreiben überholt.
    @ObservationIgnored private let writes = DispatchQueue(label: "rusampl.writes")

    public init(library: Library) {
        self.library = library
    }

    public func start() {
        loadSettings()
        reload()
        loadFolders()
        startWatching()
        run({ try $0.rescan() }) { model, _ in model.changed() }
    }

    private func run<T: Sendable>(
        on queue: DispatchQueue = .global(qos: .userInitiated),
        _ job: @escaping @Sendable (Library) throws -> T,
        then done: @escaping @MainActor (AppModel, T) -> Void
    ) {
        let library = library
        queue.async { [weak self] in
            let result = Result { try job(library) }
            Task { @MainActor in
                guard let self else { return }
                switch result {
                case .success(let value): done(self, value)
                case .failure(let e): self.error = e.localizedDescription; self.busy = nil
                }
            }
        }
    }

    private func write(_ job: @escaping @Sendable (Library) throws -> Void) {
        error = nil
        run(on: writes, job) { model, _ in model.reload() }
    }

    // MARK: Einstellungen

    private func loadSettings() {
        run(on: writes, { lib in
            (auto: try lib.setting(key: "auto_play"), dest: try lib.setting(key: "export_dest"),
             format: try lib.setting(key: "export_format"), normalize: try lib.setting(key: "export_normalize"),
             template: try lib.template(kit: nil))
        }) { model, s in
            model.autoPlay = s.auto != "0"
            model.exportDest = s.dest ?? ""
            model.exportFormat = exportFormats.first { $0.0 == s.format }?.0 ?? exportFormats[0].0
            model.normalize = s.normalize == "1"
            model.globalTemplate = s.template ?? ""
        }
    }

    private func save(_ key: String, _ value: String) {
        run(on: writes, { try $0.setSetting(key: key, value: value) }) { _, _ in }
    }

    // MARK: Liste und Ordner

    var filter: Filter {
        Filter(query: query, favorites: favoritesOnly, tag: tag, bpmMin: number(bpmMin), bpmMax: number(bpmMax),
               key: key, folder: folder ?? "", duplicates: duplicatesOnly, similarTo: similarTo ?? "")
    }

    /// Schränkt etwas die Liste ein (unabhängig von der Ansicht)?
    public var searching: Bool {
        favoritesOnly || folder != nil || ![query, tag, bpmMin, bpmMax, key].allSatisfy(\.isEmpty)
    }

    public var filtered: Bool {
        favoritesOnly || duplicatesOnly || similarTo != nil || folder != nil || ![query, tag, bpmMin, bpmMax, key].allSatisfy(\.isEmpty)
    }

    /// Ein neuer Aufruf verwirft das Ergebnis des laufenden.
    public func reload(debounce: Bool = false) {
        listTask?.cancel()
        let library = library
        listTask = Task { [weak self] in
            if debounce { try? await Task.sleep(for: .milliseconds(150)) }
            guard !Task.isCancelled, let filter = self?.filter else { return }
            let result = await Task.detached { Result { try library.samples(f: filter) } }.value
            guard let self, !Task.isCancelled else { return }
            self.loading = false
            switch result {
            case .success(let samples):
                self.samples = samples
                if let s = self.selection, !samples.contains(where: { $0.path == s }) { self.selection = nil }
            case .failure(let e): self.error = e.localizedDescription
            }
        }
    }

    public func showAll() {
        guard similarTo != nil || duplicatesOnly || favoritesOnly || folder != nil else { return }
        (similarTo, duplicatesOnly, favoritesOnly, folder) = (nil, false, false, nil)
        reload()
    }

    /// Alles, was das Mini-Fenster nicht zeigt: Ordner, Favoriten und die Filterfelder.
    public func clearFilters() {
        (tag, bpmMin, bpmMax, key) = ("", "", "", "")
        (favoritesOnly, folder) = (false, nil)
        reload()
    }

    public var hasHiddenFilter: Bool { favoritesOnly || folder != nil || ![tag, bpmMin, bpmMax, key].allSatisfy(\.isEmpty) }

    /// Dateien, deren Inhalt mehrfach vorkommt, aus der ganzen Library.
    public func showDuplicates() {
        guard !duplicatesOnly || similarTo != nil else { return }
        (duplicatesOnly, favoritesOnly, folder, similarTo) = (true, false, nil, nil)
        reload()
    }

    /// Die Library nach Klangnähe zu `path`; Suche und Filter wirken weiter.
    public func showSimilar(_ path: String) {
        (duplicatesOnly, similarTo) = (false, path)
        reload()
    }

    public func show(folder: String?, favorites: Bool) {
        guard folder != self.folder || favorites != favoritesOnly || duplicatesOnly else { return }
        duplicatesOnly = false
        self.folder = folder
        favoritesOnly = favorites
        reload()
    }

    public func loadFolders() {
        run({ try $0.folders() }) { model, flat in
            model.folders = folderTree(flat)
            if let f = model.folder, !flat.contains(where: { $0.path == f }) {
                model.show(folder: nil, favorites: model.favoritesOnly)
            }
        }
    }

    public func addFolder(_ path: String) {
        busy = "Scanne \(path) …"
        error = nil
        run({ try $0.addFolder(path: path) }) { model, _ in
            model.busy = nil
            model.changed()
            model.startWatching()
        }
    }

    public func removeFolder(_ path: String) {
        run(on: writes, { try $0.removeFolder(path: path) }) { model, _ in
            model.changed()
            model.startWatching()
        }
    }

    private func changed() {
        reload()
        loadFolders()
        if kitsOpen { kitJob { _ in nil } }
    }

    private func startWatching() {
        let listener = Listener { [weak self] in
            Task { @MainActor in self?.changed() }
        }
        run(on: writes, { try $0.watch(listener: listener) }) { _, _ in }
    }

    // MARK: Auswahl und Vorhören

    public var selected: Sample? { samples.first { $0.path == selection } }

    private func selectionChanged() {
        (trimStart, trimEnd, peaks) = (0, 1, [])
        peakTask?.cancel()
        guard let s = selected, !s.missing else { library.stop(); return }
        if autoPlay { play() } else { library.stop() }
        let (path, library) = (s.path, library)
        let mtime = (try? FileManager.default.attributesOfItem(atPath: path)[.modificationDate]) as? Date
        let cacheKey = "\(path)\u{0}\(mtime?.timeIntervalSince1970 ?? 0)"
        if let hit = peakCache[cacheKey] { peaks = hit; return }
        peakTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(40))
            // Beim schnellen Durchlaufen wird nur das letzte Sample dekodiert.
            guard !Task.isCancelled else { return }
            let found = await Task.detached { (try? library.peaks(path: path, buckets: 1000)) ?? [] }.value
            guard let self, !Task.isCancelled else { return }
            self.peakCache[cacheKey] = found
            self.peaks = found
        }
    }

    public func play() {
        guard let s = selected, !s.missing else { library.stop(); return }
        library.playFitted(path: s.path, trim: Trim(start: trimStart, end: trimEnd, gain: dbToGain(gainDb)),
                           trackBpm: number(trackBpm), trackKey: trackKey, bpm: s.bpm, key: s.key)
    }

    public func stop() { library.stop() }

    /// Ist etwas markiert oder der Gain geändert? Dann lässt sich der Ausschnitt ziehen.
    public var hasClip: Bool { trimStart > 0 || trimEnd < 1 || gainDb != 0 }

    /// Schreibt den Ausschnitt als WAV; erst beim Ziehen, deshalb auf dem Hauptthread.
    public func clip() -> URL? {
        guard let s = selected, !s.missing else { return nil }
        do {
            return URL(fileURLWithPath: try library.clip(path: s.path, trim: Trim(start: trimStart, end: trimEnd, gain: dbToGain(gainDb))))
        } catch {
            self.error = error.localizedDescription
            return nil
        }
    }

    /// Stelle des Abspielkopfs als Anteil der Datei.
    public func playhead() -> Double? {
        guard let ms = library.positionMs(), let length = selected?.durationMs, length > 0 else { return nil }
        let at = Double(trimStart) + Double(ms) / Double(length)
        return at <= Double(trimEnd) ? at : nil
    }

    // MARK: Favoriten, Tags, BPM, Tonart

    public func toggleFavorite(_ s: Sample) {
        let (path, on) = (s.path, !s.favorite)
        write { try $0.setFavorite(path: path, on: on) }
    }

    public func addTag(_ tag: String) {
        guard let path = selection else { return }
        write { try $0.addTag(path: path, tag: tag) }
    }

    public func removeTag(_ tag: String) {
        guard let path = selection else { return }
        write { try $0.removeTag(path: path, tag: tag) }
    }

    /// Leer: wieder die Erkennung.
    public func setBpm(_ text: String) {
        guard let path = selection else { return }
        let value = number(text)
        if value == nil && !text.trimmingCharacters(in: .whitespaces).isEmpty {
            error = "keine Zahl: \(text)"
            return
        }
        write { try $0.setBpm(path: path, bpm: value) }
    }

    public func setKey(_ text: String) {
        guard let path = selection else { return }
        write { try $0.setKey(path: path, key: text) }
    }

    // MARK: Kits

    private struct KitState: Sendable {
        var kits: [Kit], kit: Int64?, pads: [Pad], categories: [String]
        var cover: String?, template: String, global: String
    }

    /// Führt `job` aus und liest die Kit-Ansicht danach neu; `job` kann ein anderes Kit wählen.
    private func kitJob(_ job: @escaping @Sendable (Library) throws -> Int64?) {
        let current = kit
        run(on: writes, { lib -> KitState in
            let wanted = try job(lib) ?? current
            let kits = try lib.kits()
            let kit = kits.first { $0.id == wanted }?.id ?? kits.first?.id
            return KitState(
                kits: kits, kit: kit,
                pads: try kit.map { try lib.pads(kit: $0) } ?? [],
                categories: try lib.categories(),
                cover: try kit.flatMap { try lib.cover(kit: $0) },
                template: try kit.flatMap { try lib.template(kit: $0) } ?? "",
                global: try lib.template(kit: nil) ?? "")
        }) { model, s in
            (model.kits, model.kit, model.pads, model.categories, model.cover) = (s.kits, s.kit, s.pads, s.categories, s.cover)
            model.kitName = s.kits.first { $0.id == s.kit }?.name ?? ""
            (model.template, model.globalTemplate) = (s.template, s.global)
        }
    }

    private func kitEdit(_ job: @escaping @Sendable (Library) throws -> Void) {
        error = nil
        kitJob { try job($0); return nil }
    }

    public func selectKit(_ id: Int64) {
        exportResult = ""
        exportFolder = nil
        kitJob { _ in id }
    }

    public func createKit(_ name: String) {
        error = nil
        kitJob { try $0.createKit(name: name) }
    }

    public func renameKit() {
        guard let kit else { return }
        let name = kitName
        kitEdit { try $0.renameKit(kit: kit, name: name) }
    }

    public func setCover(_ path: String?) {
        guard let kit else { return }
        kitEdit { try $0.setCover(kit: kit, path: path) }
    }

    public func addCategory(_ name: String) { kitEdit { try $0.addCategory(name: name) } }

    public func addPad(category: String) {
        guard let kit, let path = selection else { error = "Kit und Sample wählen"; return }
        kitEdit { try $0.addPad(kit: kit, path: path, category: category) }
    }

    /// Sofort in der Ansicht, damit ein schneller zweiter Klick vom neuen Wert ausgeht.
    public func update(_ pad: Pad, _ change: (inout Pad) -> Void) {
        guard let i = pads.firstIndex(where: { $0.id == pad.id }) else { return }
        var new = pads[i]
        change(&new)
        new.start = min(max(new.start, 0), 1)
        new.end = min(max(new.end, new.start), 1)
        pads[i] = new
        let saved = new
        kitEdit { try $0.setPad(pad: saved) }
    }

    public func removePad(_ pad: Pad) {
        let id = pad.id
        kitEdit { try $0.removePad(pad: id) }
    }

    public func tap(_ pad: Pad) {
        guard !pad.missing else { return }
        library.layer(path: pad.path, trim: Trim(start: pad.start, end: pad.end, gain: pad.gain))
    }

    /// `false`: keine Pad-Taste.
    public func tapKey(_ key: String) -> Bool {
        guard kitsOpen, key.count == 1, let i = padKeys.firstIndex(of: Character(key.lowercased())) else { return false }
        let n = padKeys.distance(from: padKeys.startIndex, to: i)
        guard n < pads.count else { return false }
        tap(pads[n])
        return true
    }

    public func export() {
        guard let kit else { error = "Kit wählen"; return }
        let (dest, normalize) = (exportDest, normalize)
        let format = exportFormats.first { $0.0 == exportFormat }?.1 ?? .wav24
        guard !dest.isEmpty else { error = "Zielordner fehlt"; return }
        let (own, global) = (template, globalTemplate)
        exportResult = "Exportiere …"
        exportFolder = nil
        run(on: writes, { lib in
            // Die Vorlagen im selben Job: getippt und gleich exportiert gilt die neue Vorlage.
            try lib.setTemplate(kit: kit, template: own)
            try lib.setTemplate(kit: nil, template: global)
            return Result { try lib.exportKit(kit: kit, dest: dest, format: format, normalize: normalize) }
        }) { model, result in
            switch result {
            case .success(let r):
                model.exportResult = "\(r.written) Dateien nach \(r.folder) · Zeile zieht den Ordner"
                model.exportFolder = r.folder
                if !r.skipped.isEmpty { model.exportResult += " · übersprungen: " + r.skipped.joined(separator: "; ") }
            case .failure(let e):
                model.exportResult = ""
                model.error = e.localizedDescription
            }
        }
    }

    /// Nur die globale Vorlage; die Kit-Vorlage gehört der Kit-Ansicht.
    public func saveGlobalTemplate() {
        let global = globalTemplate
        run(on: writes, { try $0.setTemplate(kit: nil, template: global) }) { _, _ in }
    }

    public func saveTemplates() {
        let (kit, own, global) = (kit, template, globalTemplate)
        kitEdit { lib in
            if let kit { try lib.setTemplate(kit: kit, template: own) }
            try lib.setTemplate(kit: nil, template: global)
        }
    }
}
