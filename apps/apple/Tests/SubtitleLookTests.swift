import Foundation
import SwiftUI
import Testing

// The subtitle looks on Apple (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1, 2.4.7, 2.6): each look's values
// as the design page's LOOKS and NETFLIX, the size as a share of the picture, the line limit against the shared
// vectors, where System font and Black band sit, Settings' look chooser and the File size switch.

private let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")

private func source(_ path: String) throws -> String {
    try String(contentsOf: app.appending(path: path), encoding: .utf8)
}

@Test func theDefaultLookIsWhiteBoldWithASoftShadowAndNoBox() {
    let spec = SubtitleLooks.spec(.standard)
    #expect(spec.face == .inter && spec.weight == .bold && spec.color == .white)
    #expect(spec.share == 5.6 && spec.phoneShare == 6.0 && spec.lineHeight == 1.25)
    #expect(spec.box == .none && spec.edge == 0 && spec.limit == 42)
    #expect(spec.shadows == [.init(blur: 0.14, opacity: 1), .init(blur: 0.06, opacity: 0.8)])
}

@Test func eachLookKeepsTheDesignsValues() {
    let s = SubtitleLooks.spec
    // Classic is today's: drawn in the caption style, never wrapped.
    #expect(s(.classic).limit == nil && s(.classic).box == .line && s(.classic).share == 4.07)
    #expect(s(.cleanEdge).edge == 0.045 && s(.cleanEdge).weight == .semibold && s(.cleanEdge).box == .none)
    #expect(s(.softBox).box == .block && s(.softBox).fill == .black.opacity(0.72) && s(.softBox).radius == 0.2)
    #expect(s(.bars).box == .line && s(.bars).fill == .black && s(.bars).radius == 0)
    #expect(s(.yellow).color == Color(red: 1, green: 228 / 255, blue: 107 / 255) && s(.yellow).edge == 0.065)
    #expect(s(.system).face == .system && s(.system).lowered)
    #expect(s(.large).limit == 37 && s(.large).floor && s(.large).share == 6.4 && s(.large).phoneShare == 7.0)
    #expect(s(.serif).face == .serif && s(.serif).color == Color(red: 246 / 255, green: 239 / 255, blue: 223 / 255))
    // Glass: flat glass at 80% (no blur in a caption view), a capsule per line with a hairline edge.
    #expect(s(.glass).fill == Color(red: 38 / 255, green: 38 / 255, blue: 40 / 255).opacity(0.8))
    #expect(s(.glass).radius == nil && s(.glass).hairline && s(.glass).box == .line)
    #expect(s(.band).band && s(.band).share == 4.8)
    #expect(s(.mono).face == .mono && s(.mono).weight == .medium && s(.mono).limit == 38 && s(.mono).flushLeft && s(.mono).box == .block)
    // Every look but the two block looks and the line looks draws no box.
    #expect(SubtitleLook.allCases.filter { s($0).box != .none } == [.classic, .softBox, .bars, .glass, .mono])
}

/// 2.1.3: a share of the picture's own height, times the Size step and the caption scale, never under the floor.
@Test func theSizeIsAShareOfThePicturesHeight() {
    // A TV's full 1080 picture: 5.6% is 60.48 pt; an iPhone across, its phone share.
    #expect(abs(SubtitleLooks.points(.standard, pictureHeight: 1080, phone: false, size: .medium, captionScale: 1) - 60.48) < 0.001)
    #expect(abs(SubtitleLooks.points(.standard, pictureHeight: 353, phone: true, size: .medium, captionScale: 1) - 21.18) < 0.001)
    // The Size step and the system's caption scale multiply it.
    #expect(abs(SubtitleLooks.points(.standard, pictureHeight: 1080, phone: false, size: .large, captionScale: 1) - 75.6) < 0.001)
    #expect(abs(SubtitleLooks.points(.mono, pictureHeight: 1000, phone: false, size: .medium, captionScale: 1.5) - 78) < 0.001)
    // An upright phone's small picture never draws under the floor.
    #expect(SubtitleLooks.points(.band, pictureHeight: 163, phone: true, size: .small, captionScale: 1, floor: 15) == 15)
}

/// The shared vectors (apps/shared/cue-wrap-vectors.json): every case reads the same on Apple, counting graphemes.
@Test func theLineLimitFollowsTheSharedVectors() throws {
    let url = app.appending(path: "../../shared/cue-wrap-vectors.json")
    let json = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    let limits = try #require(json["limits"] as? [String: Any])
    for look in SubtitleLook.allCases {
        #expect(SubtitleLooks.spec(look).limit == limits[look.rawValue] as? Int, "\(look)")
    }
    let cases = try #require(json["cases"] as? [[String: Any]])
    #expect(cases.count >= 16)
    for c in cases {
        let look = try #require(SubtitleLook(rawValue: c["look"] as? String ?? ""))
        let out = CueWrap.wrap(c["in"] as? String ?? "", limit: SubtitleLooks.spec(look).limit, positioned: c["positioned"] as? Bool ?? false)
        #expect(out == c["out"] as? String, "\(c["rule"] ?? "")")
    }
    // Tags never count.
    #expect(CueWrap.visible("<i>ab</i> c") == 4)
}

/// System font sits at half the default height; Black band moves into the film's lower band when it holds the lines.
@Test func systemFontSitsLowerAndBlackBandTakesTheBand() {
    #expect(SubtitleLooks.position(.system, PlayerLayout.defaultPosition) == 4)
    // A height the viewer chose stays theirs; other looks keep the profile's.
    #expect(SubtitleLooks.position(.system, 16) == 16)
    #expect(SubtitleLooks.position(.standard, PlayerLayout.defaultPosition) == PlayerLayout.defaultPosition)
    // A 2.39:1 film on a 1080 TV: a 134 pt band holds two 50 pt lines, centred in it.
    let picture = 1920 / 2.39
    let band = (1080 - picture) / 2
    let foot = SubtitleLooks.bandFoot(screenHeight: 1080, pictureHeight: picture, boxHeight: 100)
    #expect(abs((foot ?? 0) - (1080 - (band - 100) / 2)) < 0.001)
    // A 16:9 show has no band; three lines do not fit the film's.
    #expect(SubtitleLooks.bandFoot(screenHeight: 1080, pictureHeight: 1080, boxHeight: 60) == nil)
    #expect(SubtitleLooks.bandFoot(screenHeight: 1080, pictureHeight: picture, boxHeight: 150) == nil)
}

/// Classic draws in the caption style, and so does every look while the viewer's style insists (2.1.5).
@Test func theCaptionStyleDrawsClassicAndWinsWhereItInsists() throws {
    #expect(SubtitleLooks.drawn(.standard, systemInsists: false))
    #expect(!SubtitleLooks.drawn(.classic, systemInsists: false))
    #expect(!SubtitleLooks.drawn(.mono, systemInsists: true))
    let screen = try source("Player/PlayerScreen.swift")
    let block = try body(of: "struct SubtitleBlock: View", in: screen)
    #expect(block.contains("let drawn = SubtitleLooks.drawn(look, systemInsists: insists)"))
    #expect(block.contains("LookLines(text: text, look: look, points: points, face: style.face, unboxed: oneBox)"))
    // Classic still wraps at its look's limit: none.
    #expect(block.contains("SubtitleLine(text: CueWrap.wrap(text, limit: SubtitleLooks.spec(look).limit), style: style, points: points, boxed: !oneBox)"))
    #expect(wired(screen, "look: model.subtitleLook, insists: model.captionInsists, pictureHeight: picture, phone: phoneIdiom,"))
    #expect(try source("Player/PlayerModel.swift").contains("var subtitleLook: SubtitleLook { prefs.snapshot?.subtitleLook ?? .standard }"))
}

/// the viewer's caption font keeps the look's weight (Default stays bold in it); Mono keeps its own face.
@Test func aCaptionFontKeepsTheLooksWeight() {
    let bold = SubtitleLooks.spec(.standard)
    #expect(SubtitleLooks.font(bold, points: 20, face: "Helvetica") == Font.custom("Helvetica", fixedSize: 20).weight(.bold))
    #expect(SubtitleLooks.font(bold, points: 20, face: "Helvetica") != Font.custom("Helvetica", fixedSize: 20))
    #expect(SubtitleLooks.font(bold, points: 20, face: nil) == Font.custom("Inter", fixedSize: 20).weight(.bold))
    #expect(SubtitleLooks.font(SubtitleLooks.spec(.mono), points: 20, face: nil) == Font.custom("IBMPlexMono-Medium", fixedSize: 20))
}

/// each shadow is cast by the glyphs alone, as CSS draws a list: two hard shadows 10 pt down darken 10 pt
/// under the glyphs, never 20 (one folded over the other casts the first shadow's own shadow).
@MainActor @Test func shadowsAreCastByTheGlyphsAlone() throws {
    let hard = LookSpec.Shadow(blur: 0, drop: 1, opacity: 1)
    let view = Rectangle().fill(.white).frame(width: 10, height: 10)
        .modifier(LookShadows(shadows: [hard, hard], points: 10))
        .frame(width: 20, height: 40, alignment: .top)
    let renderer = ImageRenderer(content: view)
    renderer.scale = 1
    let image = try #require(renderer.cgImage)
    let data = try #require(image.dataProvider?.data)
    let bytes = Array(UnsafeBufferPointer(start: CFDataGetBytePtr(data), count: CFDataGetLength(data)))
    let alpha = { (y: Int) in Double(bytes[y * image.bytesPerRow + 5 * image.bitsPerPixel / 8 + 3]) / 255 }
    #expect(alpha(5) > 0.9 && alpha(15) > 0.9, "the glyphs and their shadow")
    #expect(alpha(25) < 0.1, "a shadow of a shadow at 20 pt: \(alpha(25))")
}

/// the cue's Dynamic Type is the view's own, so a size changed in Settings redraws the cue on screen.
@Test func theCueFollowsTheTextSizeItIsDrawnAt() throws {
    let block = try body(of: "struct SubtitleBlock: View", in: try source("Player/PlayerScreen.swift"))
    #expect(block.contains("@Environment(\\.dynamicTypeSize) private var typeSize"))
    #expect(block.contains("size: typeSize)"))
}

/// A look picked in Settings reaches the playing cue (the walk on Android found it did not there): Settings writes
/// `subtitleLook` with setPrefs, the player's own settings record gets it on the same core, and its `subtitleLook`,
/// which every SubtitleBlock draws with, follows. A fresh profile reads Default.
@MainActor @Test func aLookPickedInSettingsReachesThePlayersRecord() async throws {
    let core = RealCore()
    #expect(await core.ready())
    let settings = LiveRecord<Prefs>("settings", core: core.client)
    let player = LiveRecord<Prefs>("settings", core: core.client)
    settings.start()
    player.start()
    #expect(await eventually { player.snapshot != nil })
    #expect((player.snapshot?.subtitleLook ?? .standard) == .standard)
    settings.performNow("setPrefs", ["patch": ["subtitleLook": SubtitleLook.cleanEdge.rawValue]])
    #expect(await eventually { player.snapshot?.subtitleLook == .cleanEdge })
    #expect(settings.failure == nil)
    let model = try source("Player/PlayerModel.swift")
    #expect(model.contains("prefs = LiveRecord(\"settings\", core: core)"))
    #expect(model.contains("var subtitleLook: SubtitleLook { prefs.snapshot?.subtitleLook ?? .standard }"))
    #expect(try source("Settings/SettingsScreen.swift").contains("set([\"subtitleLook\": $0.rawValue])"))
}

/// Prefs decode a look, and an older core's settings with none.
@Test func settingsDecodeTheLook() throws {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "Fixtures/settings.json")
    var json = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    json["subtitleLook"] = nil
    #expect(try JSONDecoder().decode(Prefs.self, from: JSONSerialization.data(withJSONObject: json)).subtitleLook == nil)
    json["subtitleLook"] = "cleanEdge"
    #expect(try JSONDecoder().decode(Prefs.self, from: JSONSerialization.data(withJSONObject: json)).subtitleLook == .cleanEdge)
}

/// S1 (2.6): every look named in the shared words, Default and Classic as the plan says; the chooser draws the shared
/// sample with the player's renderer, names the look under it and writes `subtitleLook`; About credits the still,
/// which the app bundles.
@Test func theLookChooserNamesEveryLookAndWritesTheProfile() throws {
    let words = StreamChoice.words.looks
    #expect(words.title == "Subtitle look")
    #expect(words.look(.standard).name == "Default" && words.look(.classic).name == "Classic")
    #expect(Set(SubtitleLook.allCases.map { words.look($0).name }).count == SubtitleLook.allCases.count)
    #expect(SubtitleLook.allCases.allSatisfy { !words.look($0).text.isEmpty })
    let settings = try source("Settings/SettingsScreen.swift")
    #expect(settings.contains("SubtitleLookChooser(selected: p.subtitleLook ?? .standard) { set([\"subtitleLook\": $0.rawValue]) }"))
    #expect(settings.contains("Text(StreamChoice.words.looks.credit).modifier(Note())"))
    let chooser = try source("Settings/SubtitleLookChooser.swift")
    #expect(wired(chooser, "SubtitleBlock( first: words.sample,"))
    // One line in every look (Mono wrapped in the shots): the tile tries smaller sizes before it lets the sample wrap.
    #expect(wired(chooser, "ViewThatFits(in: .horizontal) { ForEach(SubtitleLooks.previewSteps, id: \\.self) { step in"))
    #expect(wired(chooser, "SubtitleLooks.previewPoints(look, stillHeight: geo.size.height) * step, side: 6) .fixedSize(horizontal: true, vertical: false)"))
    #expect(SubtitleLooks.previewSteps.first == 1 && SubtitleLooks.previewSteps == SubtitleLooks.previewSteps.sorted(by: >))
    // The shared sample is the cue in every tile, the name sits under it, and the one line is said with the name.
    #expect(words.sample == "Just admit it.")
    #expect(wired(chooser, "Text(w.name) .textFont(Theme.type.callout, weight: .semibold"))
    #expect(chooser.contains(".accessibilityLabel(\"\\(w.name), \\(w.text)\")"))
    #expect(!chooser.contains("Text(w.text)"))
    // The still fills a 16:9 box of the tile's width: laid out alone, a filled image took its own width and the
    // tiles overlapped (seen in the shots).
    #expect(wired(chooser, "Color.clear .aspectRatio(16 / 9, contentMode: .fit) .background { LookStill() }"))
    #expect(chooser.contains("forResource: \"subtitle-look-still\", withExtension: \"jpg\""))
    #expect(try String(contentsOf: app.appending(path: "../project.yml"), encoding: .utf8).contains("- path: ../shared/subtitle-look-still.jpg"))
    // Larger than life: the design's 3.6 times the look's share of the still.
    #expect(abs(SubtitleLooks.previewPoints(.standard, stillHeight: 100) - 20.16) < 0.001)
}

/// S2 (2.4.7): the switch under File size names the cap in use, or Any size's reason with the switch waiting; the
/// File size row writes `sizeChosen` with the size.
@Test func theFileSizeSwitchNamesTheCapInUse() throws {
    #expect(StreamChoice.hideLargerHelp(10 * 1_073_741_824) == "Versions over 10 GB are left out of the list.")
    #expect(StreamChoice.hideLargerHelp(2 * 1_073_741_824) == "Versions over 2 GB are left out of the list.")
    #expect(StreamChoice.hideLargerHelp(nil) == "Any size: nothing is left out.")
    #expect(StreamChoice.words.settings.size.hideLarger.label == "Leave larger files out of the list")
    let screen = try source("Settings/StreamChoiceScreen.swift")
    #expect(screen.contains("patch([\"sizeLimitBytes\": $0.map { $0 as any Sendable } ?? NSNull(), \"sizeChosen\": true])"))
    #expect(screen.contains("Binding(get: { s.hideLarger ?? true }, set: { patch([\"hideLarger\": $0]) })"))
    #expect(screen.contains(".disabled(s.hideOverBytes == nil)"))
    #expect(screen.contains("Text(StreamChoice.hideLargerHelp(s.hideOverBytes))"))
}
