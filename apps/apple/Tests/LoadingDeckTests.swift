import CoreGraphics
import Foundation
import SwiftUI
import Testing

// The loading deck on Apple (plans/loading-deck-build.md 1, 2, 6b; design/loading-ideas/deck.html): the core's cards
// as it sends them, drawn in the mock's order, the head's move, the time bar, no deck over a stall or in a zap, the
// form the player sends, and the setting.

private func source(_ path: String) throws -> String {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    return try String(contentsOf: app.appending(path: path), encoding: .utf8)
}

/// A card as the core sends it: every field present, the empty ones null or empty.
private func cardJSON(_ fields: [String: Any]) -> [String: Any] {
    var json: [String: Any] = [
        "kind": "crew", "layout": "stack", "eyebrow": "Director", "title": NSNull(), "big": false, "body": NSNull(), "lines": [],
        "chips": [], "list": NSNull(), "scores": [], "facts": [], "strip": NSNull(), "cover": NSNull(), "map": NSNull(),
        "dwellMs": 6500,
    ]
    json.merge(fields) { $1 }
    return json
}

private func card(_ fields: [String: Any]) throws -> DeckCard {
    try JSONDecoder().decode(DeckCard.self, from: JSONSerialization.data(withJSONObject: cardJSON(fields)))
}

private func view(_ fields: [String: Any], index: Int = 0, count: Int = 4, hold: Bool = false) throws -> DeckView {
    let json: [String: Any] = ["card": cardJSON(fields), "index": index, "count": count, "hold": hold]
    return try JSONDecoder().decode(DeckView.self, from: JSONSerialization.data(withJSONObject: json))
}

private var crew: [String: Any] { [
    "kind": "crew", "layout": "split", "eyebrow": "Director", "title": "Ridley Scott", "big": true,
    "body": "Has the last word on what the film is: the performances, the shots, the cut.",
    "chips": ["Nominated for the Saturn Award for Best Director, 1983"],
    "list": ["heading": "Also directed", "rows": [["text": "Gladiator", "value": "2000"], ["text": "Alien", "value": "1979"]]],
    "dwellMs": 8100,
] }

private var map: [String: Any] { [
    "x": 271, "y": 471, "w": 918, "h": 459, "land": [[300, 500, 400, 500, 400, 600], [500, 500, 510]],
    "points": [
        ["x": 351, "y": 818, "label": "Filmed in Los Angeles", "main": true], ["x": 463, "y": 777, "label": "1", "main": false],
        ["x": 1109, "y": 583, "label": "2", "main": false],
    ],
    "route": true,
] }

@Test func everyCardDrawsInTheMocksOrder() throws {
    #expect(DeckRules.Section.allCases == [.eyebrow, .title, .strip, .body, .scores, .lines, .chips, .list, .facts, .cover, .map])
    let episode = try card([
        "kind": "episode", "eyebrow": "Season 1, episode 1 of 7", "title": "Pilot", "strip": ["index": 0, "count": 7],
        "facts": [["label": "First aired", "value": "20 January 2008, AMC"]],
    ])
    #expect(DeckRules.sections(episode).main == [.eyebrow, .title, .strip, .facts] && DeckRules.sections(episode).side.isEmpty)
    // Split: the list (and facts) at the right with no map; the map alone at the right when there is one.
    let split = DeckRules.sections(try card(crew))
    #expect(split.main == [.eyebrow, .title, .body, .chips] && split.side == [.list])
    let whereCard = try card(["kind": "where", "layout": "split", "facts": [["label": "1. United States", "value": "25 June 1982"]], "map": map])
    #expect(DeckRules.sections(whereCard).main == [.eyebrow, .facts] && DeckRules.sections(whereCard).side == [.map])
    let page = try card(["kind": "page", "layout": "cover", "title": "Do Androids Dream of Electric Sheep?", "cover": ["title": "Do Androids Dream of Electric Sheep?", "author": "Philip K. Dick"]])
    #expect(DeckRules.sections(page).side == [.cover])
    // An empty strip, list or title draws nothing.
    let empty = try card(["strip": ["index": 0, "count": 0], "list": ["heading": "Also directed", "rows": []], "title": ""])
    #expect(DeckRules.sections(empty).main == [.eyebrow])
}

@Test func careerLinesReadAtTitleSize() throws {
    let career = try card(["kind": "career", "lines": [[["text": "Scott made it after ", "strong": false], ["text": "Alien", "strong": true]]]])
    #expect(DeckRules.leadLines(career))
    #expect(!DeckRules.leadLines(try card(["lines": [[["text": "x", "strong": false]]], "title": "Ridley Scott"])))
    #expect(!DeckRules.leadLines(try card(["lines": [[["text": "x", "strong": false]]], "scores": [["value": "89%", "source": "Rotten Tomatoes", "note": NSNull()]]])))
    #expect(!DeckRules.leadLines(try card(crew)))
}

@Test func theTimeBarRestartsPerCardAndHidesOnHold() throws {
    #expect(DeckRules.barShown(try view(crew, count: 4)))
    #expect(!DeckRules.barShown(try view(crew, count: 4, hold: true)), "every card shown: the last stays with no bar")
    #expect(!DeckRules.barShown(try view(crew, count: 1)), "an autoplayed episode's one card has no bar")
    // A push of the same card each second keeps its bar; the next card restarts it.
    #expect(DeckRules.cardKey(try view(crew, index: 1)) == DeckRules.cardKey(try view(crew, index: 1, count: 5)))
    #expect(DeckRules.cardKey(try view(crew, index: 1)) != DeckRules.cardKey(try view(crew, index: 2)))
}

@Test func aStallOrAZapShowsNoDeck() throws {
    let deck = try view(crew)
    #expect(DeckRules.shown(deck, starting: true, zapping: false) == deck)
    #expect(DeckRules.shown(deck, starting: false, zapping: false) == nil, "a stall after the first frame")
    #expect(DeckRules.shown(deck, starting: true, zapping: true) == nil, "a zap's cards would name the title")
    #expect(DeckRules.shown(nil, starting: true, zapping: false) == nil)
    let overlay = try body(of: "private struct StatusOverlay: View", in: try source("Player/PlayerScreen.swift"))
    #expect(overlay.contains("deck: DeckRules.shown(model.playback?.deck, starting: true, zapping: zapping),"))
    let start = try #require(overlay.range(of: "LoadingLayer("))
    #expect(overlay[..<start.lowerBound].contains("} else if LoadingRules.starting(status, firstFrame: model.firstFrameMs != nil) {"),
            "the deck is drawn outside a start")
}

@Test func theFormIsTheDevicesAndAutoplayOpensTheEpisodeCardOnly() throws {
    #expect(DeckRules.form(tv: true, phone: false) == "tv")
    #expect(DeckRules.form(tv: false, phone: true) == "phone")
    #expect(DeckRules.form(tv: false, phone: false) == "desktop", "the iPad and the Mac take the TV layout scaled")
    let model = try source("Player/PlayerModel.swift")
    let run = try body(of: "func run() async", in: model)
    #expect(run.contains(#"params["form"] = DeckRules.form"#))
    #expect(run.contains(#"if route.autoNext { params["autoNext"] = true }"#))
    #expect(try body(of: "func playNext(auto: Bool = false) async", in: model).contains("started.autoNext = auto"))
    // The two ends of an episode that autoplay; Play now, Next and Next episode are presses.
    #expect(try body(of: "private func engineEnded()", in: model).contains("Task { await playNext(auto: true) }"))
    #expect(model.contains("Task { await self.playNext(auto: true) }"))
    #expect(model.components(separatedBy: "playNext(auto: true)").count == 3)
    // A hand retry of a failed autoplayed episode is a press: it no longer sends autoNext.
    #expect(try body(of: "func reopen()", in: model).contains("route.autoNext = false"))
    for file in ["Player/UpNextCard.swift", "Player/PlayerControls.swift"] {
        #expect(!(try source(file)).contains("playNext(auto:"), "a press counts as autoplay in \(file)")
    }
}

@Test func theHeadMovesToTheTopLeftAndTheCardSitsUnderIt() {
    // TV: the safe area of the canvas, the card 190 under the head and 70 over the foot.
    let tv = DeckRules.placement(full: CGSize(width: 1920, height: 1080), safe: EdgeInsets(), phone: false, backRight: 0)
    #expect(tv.head == CGPoint(x: 80, y: 60))
    #expect(tv.area == CGRect(x: 80, y: 250, width: 1760, height: 700))
    // The Mac: the canvas scaled, the head right of Back.
    let mac = DeckRules.placement(full: CGSize(width: 960, height: 540), safe: EdgeInsets(), phone: false, backRight: 84)
    #expect(mac.head == CGPoint(x: 100, y: 30) && mac.area.minX == 40 && mac.area.minY == 125)
    // The phone across with its cutout: the head right of Back, the card clear of the cutout.
    let across = DeckRules.placement(
        full: CGSize(width: 844, height: 390), safe: EdgeInsets(top: 0, leading: 47, bottom: 21, trailing: 47), phone: true, backRight: 91)
    #expect(across.head == CGPoint(x: 99, y: 12))
    #expect(across.area == CGRect(x: 67, y: 70, width: 710, height: 289))
    // Upright: the head under the Back row.
    let upright = DeckRules.placement(
        full: CGSize(width: 390, height: 844), safe: EdgeInsets(top: 47, leading: 0, bottom: 34, trailing: 0), phone: true, backRight: 54)
    #expect(upright.head == CGPoint(x: 20, y: 47 + PhoneFrame.topGap + 44 + 8) && upright.area.minY == upright.head.y + 90)
    // The logo in the head: the mock's 360 on the TV canvas (held to 140 tall), 150 on the phone (48 tall).
    #expect(LoadingRules.markWidth(ratio: 4, in: CGSize(width: 1920, height: 1080), phone: false, deck: true) == 360)
    #expect(LoadingRules.markWidth(ratio: 2, in: CGSize(width: 1920, height: 1080), phone: false, deck: true) == 280)
    #expect(LoadingRules.markWidth(ratio: 2, in: CGSize(width: 844, height: 390), phone: true, deck: true) == 96)
    // Two columns: the map takes the larger share, a list the smaller, the cover its own width.
    #expect(DeckRules.columns(width: 1090, gap: 90, side: [.map], cover: 330).main == 1000 / 2.3)
    #expect(abs(DeckRules.columns(width: 1090, gap: 90, side: [.list], cover: 330).main - 1000 * 1.15 / 2.15) < 1e-9)
    #expect(DeckRules.columns(width: 1090, gap: 80, side: [.cover], cover: 330) == (main: 680, side: 330))
}

@Test func theMapIsDrawnFromTheCoresIntegerRings() throws {
    let m = try #require(try card(["map": map]).map)
    // Units to points: the view is 459 wide, half the map's 918.
    #expect(DeckRules.points([300, 500, 400, 600], map: m, width: 459) == [CGPoint(x: 14.5, y: 14.5), CGPoint(x: 64.5, y: 64.5)])
    // A ring of fewer than three points draws nothing.
    let land = DeckRules.land(m, width: 918).boundingRect
    #expect(land == CGRect(x: 29, y: 29, width: 100, height: 100))
    // The dashed route runs through the release places, never the filming place.
    #expect(DeckRules.route(m).map(\.label) == ["1", "2"])
    let noRoute = try #require(try card(["map": map.merging(["route": false]) { $1 }]).map)
    #expect(DeckRules.route(noRoute).isEmpty)
}

/// Never focusable, never announced; the crossfade and the head's move are cut under reduced motion, the bar runs.
@Test func theDeckTakesNoFocusAndSaysNothingWhenACardChanges() throws {
    let deck = try source("Player/LoadingDeck.swift")
    for word in ["Button", ".focusable", ".focused(", "AccessibilityNotification", "updatesFrequently", ".onTapGesture"] {
        #expect(!deck.contains(word), "the deck has \(word)")
    }
    #expect(deck.contains(".animation(reduceMotion ? nil : Theme.Motion.panel, value: key)"))
    #expect(deck.contains("withAnimation(.linear(duration: Double(ms) / 1000)) { full = true }"), "the bar stops under reduced motion")
    let layer = try source("Player/LoadingLayer.swift")
    #expect(layer.contains(".animation(reduceMotion ? nil : Theme.Motion.panel, value: carded)"))
    #expect(layer.contains("LinearGradient(colors: [.black.opacity(0.3), .black.opacity(0.55)]"), "the shade is gone")
}

@Test func settingsTurnsTheFactsOffUnderUpNext() throws {
    let settings = try source("Settings/SettingsScreen.swift")
    #expect(settings.contains("panel {\n                            upNext(p)\n                            deckWhileLoading(p)\n                        }"))
    let row = try body(of: "private func deckWhileLoading(_ p: Prefs) -> ChipRow<Bool>", in: settings)
    #expect(row.contains(#"label: "Facts while a title starts""#))
    #expect(row.contains("p.deckWhileLoading ?? true"), "an older core's missing value reads as on")
    #expect(row.contains(#"set(["deckWhileLoading": value])"#))
}

/// A snapshot from an older core has no deck, and one from this core decodes its card.
@Test func theDeckDecodesAndAnOlderCoreSendsNone() throws {
    // The settings fixture is a full snapshot from a core that has no such setting.
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "Fixtures/settings.json")
    var json = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    #expect(try JSONDecoder().decode(Prefs.self, from: JSONSerialization.data(withJSONObject: json)).deckWhileLoading == nil)
    json["deckWhileLoading"] = false
    #expect(try JSONDecoder().decode(Prefs.self, from: JSONSerialization.data(withJSONObject: json)).deckWhileLoading == false)
    let deck = try view(crew, index: 2, count: 6)
    #expect(deck.index == 2 && deck.count == 6 && deck.card.list?.rows.count == 2 && deck.card.dwellMs == 8100)
}

/// A small window or an iPad held upright scales the TV canvas down; text never falls under the caption size.
@Test func deckTextNeverFallsUnderTheCaptionSize() throws {
    let small = DeckSizes(phone: false, k: 0.36)
    #expect(small.px(Theme.typeTV.callout, 13) < Theme.type.caption, "the scaled size alone is too small")
    #expect(small.text(Theme.typeTV.callout, 13) == Theme.type.caption)
    #expect(DeckSizes(phone: false, k: 1).text(Theme.typeTV.body, 15) == Theme.typeTV.body, "a large canvas keeps its size")
    #expect(DeckSizes(phone: true, k: 1).text(Theme.typeTV.body, 15) == 15)
    let deck = try source("Player/LoadingDeck.swift")
    #expect(deck.components(separatedBy: ".textFont(s.px(").count == 3 && !deck.contains("? s.px(Theme.typeTV"), "only the cover's drawn text skips the floor")
}

/// The player's title view is read only while a start runs: it closes at the first frame once it has answered.
@Test func theTitleViewClosesAtTheFirstFrameOnceItAnswered() throws {
    let model = try source("Player/PlayerModel.swift")
    #expect(try body(of: "func firstFrame()", in: model).contains("if titleKnown { titleView.stop() }"))
    #expect(try body(of: "func stop()", in: try source("Title/TitleModel.swift")).contains("task?.cancel()"))
}
