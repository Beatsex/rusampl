import Foundation

public let gainMin: Float = -24
public let gainMax: Float = 12
/// Tasten der Pads in Reihenfolge.
public let padKeys = "1234567890qwertyuiop"

public func dbToGain(_ db: Float) -> Float { pow(10, db / 20) }

/// Auf halbe dB gerundet.
public func gainToDb(_ gain: Float) -> Float { (20 * log10(max(gain, 0.001)) * 2).rounded() / 2 }

/// Leer oder keine Zahl: nil. Komma wie Punkt.
public func number(_ text: String) -> Double? {
    Double(text.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: ",", with: "."))
}

/// BPM mit höchstens einer Nachkommastelle.
public func bpmText(_ bpm: Double) -> String {
    let r = (bpm * 10).rounded() / 10
    return r == r.rounded() ? String(Int(r)) : String(r)
}

public func fileName(_ path: String) -> String {
    let name = URL(fileURLWithPath: path).lastPathComponent
    return name.isEmpty ? path : name
}

/// Bässe rot, Mitten grün, Höhen blau; das stärkste Band leuchtet voll. Komponenten 0...1.
public func bandColor(_ p: Peak) -> (r: Double, g: Double, b: Double) {
    let top = max(p.low, p.mid, p.high, .ulpOfOne)
    // Sockel, damit reines Blau auf dunklem Grund lesbar bleibt.
    func channel(_ v: Float) -> Double { Double(64 + 191 * v / top) / 255 }
    return (channel(p.low), channel(p.mid), channel(p.high))
}

public struct FolderNode: Identifiable, Hashable {
    public let id: String
    /// Nil: keine Unterordner (kein Aufklapppfeil).
    public var children: [FolderNode]?
    public let isRoot: Bool
}

/// Baum aus der flachen Liste des Kerns (Eltern vor Kindern, `depth` 0 = Library-Ordner).
public func folderTree(_ flat: [Folder]) -> [FolderNode] {
    var i = 0
    func level(_ depth: UInt32) -> [FolderNode] {
        var out: [FolderNode] = []
        while i < flat.count, flat[i].depth == depth {
            let path = flat[i].path
            i += 1
            let below = level(depth + 1)
            out.append(FolderNode(id: path, children: below.isEmpty ? nil : below, isRoot: depth == 0))
        }
        return out
    }
    return level(0)
}
