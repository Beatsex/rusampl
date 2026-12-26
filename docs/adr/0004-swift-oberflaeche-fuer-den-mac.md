# Swift-Oberfläche für den Mac

Ergänzt ADR 0002: Auf dem Mac bekommt rusampl eine eigene Oberfläche in SwiftUI (`macos/`) über demselben `rusampl-core`, verbunden mit UniFFI (`crates/ffi`), wie rustyfiles seine Mac-App baut. Die GPUI-App bleibt die Oberfläche für Windows. Verworfen: eine selbst geschriebene C-Schnittstelle (mehr unsicherer Code als UniFFI) und AppKit wie bei rustyfiles (deutlich mehr Code; SwiftUI reicht, bis die Liste messbar zu langsam ist).

Folgen: Neue Funktionen müssen in zwei Oberflächen gebaut werden. Die Mac-App braucht macOS 26 (Liquid Glass). `crates/ffi` ist ein eigener Workspace, weil `panic = "abort"` und `strip` der Wurzel nicht zu UniFFI passen. Bauen: `macos/build.sh`.
