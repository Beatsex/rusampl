import SwiftUI

/// Die dunkle Palette von rustyfiles, wie sie auch die Windows-App nutzt.
enum Theme {
    /// Helles Lila für Schrift und Symbole auf Dunkel; Flächen mit weißer Schrift nehmen `accentFill`.
    static let accent = Color(hex: 0xbba6e6)
    static let accentFill = Color(hex: 0x8764b8)
    static let windowWash = Color(hex: 0x202020).opacity(0.40)
    static let contentWash = Color(hex: 0x141414).opacity(0.45)
    static let tile = Color.white.opacity(0.05)
    static let border = Color.white.opacity(0.08)
    static let selection = Color.white.opacity(0.085)
    static let folder = Color(hex: 0xf2b33d)
    static let audio = Color(hex: 0xff9f0a)
}

extension Color {
    init(hex: UInt32) {
        self.init(.sRGB, red: Double(hex >> 16 & 0xff) / 255, green: Double(hex >> 8 & 0xff) / 255, blue: Double(hex & 0xff) / 255)
    }
}

extension View {
    /// Eingabefeld als Pille, wie die Adresszeile in rustyfiles.
    func pill() -> some View {
        textFieldStyle(.plain)
            .padding(.horizontal, 12)
            .frame(height: 30)
            .background(Theme.tile, in: .capsule)
            .overlay(Capsule().stroke(Theme.border))
    }
}
