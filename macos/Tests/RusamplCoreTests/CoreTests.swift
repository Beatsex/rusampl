import Foundation
import XCTest
@testable import RusamplCore

/// 0,1 s Mono-WAV, 16 Bit, 44,1 kHz.
private func writeWav(_ url: URL) throws {
    let frames = 4410
    var d = Data()
    func put<T: FixedWidthInteger>(_ v: T) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
    d.append(contentsOf: Array("RIFF".utf8)); put(UInt32(36 + frames * 2))
    d.append(contentsOf: Array("WAVEfmt ".utf8)); put(UInt32(16)); put(UInt16(1)); put(UInt16(1))
    put(UInt32(44100)); put(UInt32(88200)); put(UInt16(2)); put(UInt16(16))
    d.append(contentsOf: Array("data".utf8)); put(UInt32(frames * 2))
    for i in 0..<frames { put(Int16(i % 100 * 100)) }
    try d.write(to: url)
}

final class CoreTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir.appendingPathComponent("lib/drums"), withIntermediateDirectories: true)
        try writeWav(dir.appendingPathComponent("lib/drums/kick.wav"))
    }

    override func tearDownWithError() throws { try FileManager.default.removeItem(at: dir) }

    func testLibraryThroughTheBridge() throws {
        let lib = try Library(dbPath: dir.appendingPathComponent("db/library.db").path)
        let root = dir.appendingPathComponent("lib").path
        try lib.addFolder(path: root)
        var filter = Filter(query: "kick", favorites: false, tag: "", bpmMin: nil, bpmMax: nil, key: "", folder: root, duplicates: false, similarTo: "")
        let found = try lib.samples(f: filter)
        XCTAssertEqual(found.count, 1)
        let path = found[0].path

        try lib.setFavorite(path: path, on: true)
        try lib.addTag(path: path, tag: "hart")
        try lib.setBpm(path: path, bpm: 128)
        filter.favorites = true
        filter.tag = "hart"
        filter.bpmMin = 120
        XCTAssertEqual(try lib.samples(f: filter).first?.bpm, 128)

        XCTAssertEqual(folderTree(try lib.folders()).first?.children?.count, 1)
        XCTAssertEqual(try lib.peaks(path: path, buckets: 10).count, 10)

        let kit = try lib.createKit(name: "Set")
        try lib.addPad(kit: kit, path: path, category: "Kick")
        let out = dir.appendingPathComponent("out").path
        let report = try lib.exportKit(kit: kit, dest: out, format: .wav24, normalize: true)
        XCTAssertEqual(report.written, 1)
        XCTAssertTrue(report.skipped.isEmpty)

        try writeWav(dir.appendingPathComponent("lib/drums/snare.wav"))
        try lib.rescan()
        XCTAssertEqual(try lib.samples(f: Filter(query: "snare", favorites: false, tag: "", bpmMin: nil, bpmMax: nil, key: "", folder: "", duplicates: false, similarTo: "")).count, 1)

        XCTAssertThrowsError(try lib.createKit(name: "  "))
        try lib.removeFolder(path: root)
        XCTAssertTrue(FileManager.default.fileExists(atPath: path))
    }

    func testHelpers() {
        XCTAssertEqual(gainToDb(dbToGain(-6)), -6)
        XCTAssertEqual(number(" 92,5 "), 92.5)
        XCTAssertNil(number(""))
        XCTAssertEqual(bpmText(128.04), "128")
        XCTAssertEqual(bandColor(Peak(all: 1, low: 1, mid: 0, high: 0)).r, 1)
        let tree = folderTree([
            Folder(path: "/a", depth: 0), Folder(path: "/a/b", depth: 1), Folder(path: "/a/b/c", depth: 2),
            Folder(path: "/d", depth: 0),
        ])
        XCTAssertEqual(tree.map(\.id), ["/a", "/d"])
        XCTAssertEqual(tree[0].children?[0].children?.map(\.id), ["/a/b/c"])
        XCTAssertNil(tree[1].children)
    }

    @MainActor
    func testModelLoadsAndTapsNothingWithoutKits() async throws {
        let lib = try Library(dbPath: dir.appendingPathComponent("library.db").path)
        try lib.addFolder(path: dir.appendingPathComponent("lib").path)
        let model = AppModel(library: lib)
        model.reload()
        for _ in 0..<200 where model.loading { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(model.samples.count, 1)
        XCTAssertFalse(model.tapKey("1"))
        model.query = "nichts"
        for _ in 0..<200 where !model.samples.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(model.samples.isEmpty)
    }
}
