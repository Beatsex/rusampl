import RusamplCore
import SwiftUI

/// Wellenform mit Trim, Gain, Tags und manuelle BPM/Tonart. Wird je Sample neu angelegt.
struct DetailView: View {
    @Bindable var model: AppModel
    let sample: Sample
    @State private var bpm = ""
    @State private var key = ""
    @State private var newTag = ""
    /// Welcher Trim-Griff gezogen wird.
    @State private var draggingStart: Bool?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(fileName(sample.path)).font(.title3.weight(.semibold)).lineLimit(1)
                Spacer()
                if model.hasClip && !sample.missing {
                    Label("Bereich ziehen", systemImage: "square.and.arrow.up.on.square")
                        .pill()
                        .onDrag { model.clip().map { NSItemProvider(object: $0 as NSURL) } ?? NSItemProvider() }
                        .help("Den markierten Ausschnitt als WAV in die DAW ziehen")
                }
                if !sample.missing { Button("Ähnliche") { model.showSimilar(sample.path) } }
                // Im Mini-Fenster ist dafür kein Platz.
                if !model.mini {
                    Text("Gain")
                    Slider(value: $model.gainDb, in: gainMin...gainMax, step: 0.5) { editing in if !editing { replay() } }
                        .frame(width: 160)
                        .accessibilityLabel("Gain")
                    Text("\(model.gainDb, specifier: "%.1f") dB").monospacedDigit().frame(width: 64, alignment: .trailing)
                }
            }
            waveform
                .frame(height: 96)
                .padding(8)
                .glassEffect(in: .rect(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.border))
            HStack {
                if !model.mini {
                    field("BPM", $bpm, width: 70) { model.setBpm(bpm) }
                    field("Tonart", $key, width: 70) { model.setKey(key) }
                    ForEach(sample.tags, id: \.self) { tag in
                        Button { model.removeTag(tag) } label: { Label(tag, systemImage: "xmark") }
                            .accessibilityLabel("Tag \(tag) entfernen")
                    }
                    TextField("+ Tag", text: $newTag).pill().frame(width: 100).onSubmit {
                        model.addTag(newTag)
                        newTag = ""
                    }
                    .accessibilityLabel("Neuer Tag")
                    Divider().frame(height: 18)
                }
                // Vorhören wie im eigenen Track; leer: wie die Datei.
                Text("Mein Track:").foregroundStyle(.secondary)
                field("BPM", $model.trackBpm, width: 60) { model.play() }
                field("Tonart", $model.trackKey, width: 60) { model.play() }
                if !sample.fileTags.isEmpty && !model.mini {
                    Text("Datei: \(sample.fileTags)").italic().foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer()
            }
        }
        .padding(.horizontal, 8)
        .padding(.bottom, 8)
        // Nach dem Neuladen (auch nach der Erkennung) zeigen die Felder den gespeicherten Stand.
        .onChange(of: sample.bpm, initial: true) { bpm = sample.bpm.map(bpmText) ?? "" }
        .onChange(of: sample.key, initial: true) { key = sample.key ?? "" }
    }

    /// Beschriftung davor, Enter übernimmt.
    private func field(_ label: String, _ text: Binding<String>, width: CGFloat, submit: @escaping () -> Void) -> some View {
        HStack(spacing: 4) {
            Text(label).foregroundStyle(.secondary).accessibilityHidden(true)
            TextField("–", text: text).pill().frame(width: width).onSubmit(submit).accessibilityLabel(label)
        }
    }

    private var waveform: some View {
        GeometryReader { geo in
            TimelineView(.animation) { _ in
                Canvas { context, size in draw(context, size) }
            }
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { drag in
                        let x = Float(min(max(drag.location.x / max(geo.size.width, 1), 0), 1))
                        // Beim Ansetzen den näheren Griff wählen.
                        let start = draggingStart ?? (abs(x - model.trimStart) <= abs(x - model.trimEnd))
                        draggingStart = start
                        if start { model.trimStart = min(x, model.trimEnd) } else { model.trimEnd = max(x, model.trimStart) }
                    }
                    .onEnded { _ in
                        draggingStart = nil
                        replay()
                    }
            )
        }
        .focusable()
        // Pfeile: Anfang in 1-%-Schritten, mit Umschalt das Ende.
        .onKeyPress(keys: [.leftArrow, .rightArrow]) { press in
            let step: Float = press.key == .leftArrow ? -0.01 : 0.01
            if press.modifiers.contains(.shift) {
                model.trimEnd = min(max(model.trimEnd + step, model.trimStart), 1)
            } else {
                model.trimStart = min(max(model.trimStart + step, 0), model.trimEnd)
            }
            replay()
            return .handled
        }
        .accessibilityElement()
        .accessibilityLabel("Trim: \(Int(model.trimStart * 100)) bis \(Int(model.trimEnd * 100)) Prozent")
    }

    private func replay() {
        if model.autoPlay { model.play() }
    }

    private func draw(_ context: GraphicsContext, _ size: CGSize) {
        let (w, h) = (size.width, size.height)
        let step = w / CGFloat(max(model.peaks.count, 1))
        for (i, p) in model.peaks.enumerated() {
            let ph = max(h * CGFloat(p.all), 1)
            let c = bandColor(p)
            context.fill(
                Path(CGRect(x: step * CGFloat(i), y: (h - ph) / 2, width: max(step, 1), height: ph)),
                with: .color(Color(red: c.r, green: c.g, blue: c.b)))
        }
        let start = w * CGFloat(model.trimStart)
        let end = w * CGFloat(model.trimEnd)
        context.fill(Path(CGRect(x: 0, y: 0, width: start, height: h)), with: .color(.black.opacity(0.6)))
        context.fill(Path(CGRect(x: end, y: 0, width: w - end, height: h)), with: .color(.black.opacity(0.6)))
        for (x, flag) in [(start, start), (end - 2, end - 9)] {
            context.fill(Path(CGRect(x: x, y: 0, width: 2, height: h)), with: .color(.primary))
            context.fill(Path(CGRect(x: flag, y: 0, width: 9, height: 9)), with: .color(.primary))
        }
        if let at = model.playhead() {
            context.fill(Path(CGRect(x: w * CGFloat(at), y: 0, width: 2, height: h)), with: .color(.primary))
        }
    }
}
