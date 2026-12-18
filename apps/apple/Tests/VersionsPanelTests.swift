import Foundation
import Testing

// The versions panel over the player (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3) and the size filter's
// foot (2.4.6): one test per rule of VersionsPanelRules, then the wiring the player and the page read from source.

private typealias Rules = VersionsPanelRules

/// A row: `quality`, a torrent with `seeds` (nil: a direct link), and its size in GB.
private func row(_ key: String, _ quality: String, seeds: Int? = 12, gb: Double? = 2, line: String? = "quick") -> String {
    let status = seeds.map { #"{"kind": "torrent", "seeds": \#($0)}"# } ?? #"{"kind": "direct"}"#
    let kind = seeds == nil ? "direct" : "torrent"
    let size = gb.map { String(Int64($0 * 1_073_741_824)) } ?? "null"
    let said = line.map { #", "line": {"kind": "\#($0)"}"# } ?? ""
    return #"{"key": "\#(key)", "quality": "\#(quality)", "features": [], "sizeBytes": \#(size), "status": \#(status), "kind": "\#(kind)", "via": "Sample Source", "releaseName": "A.mkv", "languages": [], "reasons": [], "group": "best", "failoverCount": 0\#(said)}"#
}

/// A snapshot with the pick `a` (1080p), rows a to e in their sections and, when given, what the size filter hid.
private func snapshot(hidden: String? = nil, showing: Bool? = nil, pickInRows: Bool = true) throws -> VersionsSnapshot {
    let pick = row("a", "1080p", seeds: 1204, gb: 4)
    let rows = [pickInRows ? pick : nil, row("b", "1080p"), row("c", "720p"), row("d", "4K", gb: 9), row("e", "WEB-DL", seeds: nil, gb: nil)]
        .compactMap { $0 }.joined(separator: ", ")
    let larger = (hidden.map { #", "largerHidden": \#($0)"# } ?? "") + (showing.map { #", "showingLarger": \#($0)"# } ?? "")
    let json = #"""
        {"recommended": \#(pick), "rows": [\#(rows)], "pendingAddons": [], "slowAddons": [], "failedAddons": [], "done": true, "frozen": true,
         "sections": [{"quality": "uhd", "keys": ["d"]}, {"quality": "fhd", "keys": [\#(pickInRows ? #""a", "# : "")"b"]}, {"quality": "hd", "keys": ["c"]}, {"quality": "other", "keys": ["e"]}]\#(larger)}
        """#
    return try JSONDecoder().decode(VersionsSnapshot.self, from: Data(json.utf8))
}

private let gb: Int64 = 1_073_741_824

private let fourKHidden = #"{"count": 3, "overBytes": 10737418240, "byQuality": {"uhd": 3, "fhd": 0, "hd": 0, "other": 0}, "direct": 0}"#

@Test func thePanelListsThePickOnceAndMarksItBestPick() throws {
    let s = try snapshot()
    let all = Rules.rows(s)
    #expect(all.map(\.key) == ["d", "a", "b", "c", "e"])
    #expect(all.first { $0.key == "a" }?.pick == true)
    #expect(all.filter { $0.pick == true }.count == 1)
    // A pick the rows do not hold (an older core) comes first, still Best pick.
    let older = Rules.rows(try snapshot(pickInRows: false))
    #expect(older.first?.key == "a" && older.first?.pick == true)
    #expect(older.count == 5)
}

@Test func eachFilterHasItsCountAndDirectLinksOnlyWhenAnyPlays() throws {
    let s = try snapshot()
    let all = Rules.rows(s)
    let chips = Rules.filters(all, in: s)
    #expect(chips.map(\.label) == ["All", "4K", "1080p", "720p and below", "Other", "Direct links"])
    #expect(chips.map(\.count) == [5, 1, 2, 1, 1, 1])
    #expect(chips[2].spoken == "1080p, 2 versions")
    #expect(Rules.rows(.section("fhd"), all, in: s).map(\.key) == ["a", "b"])
    #expect(Rules.rows(.direct, all, in: s).map(\.key) == ["e"])
    // No direct link: no Direct links filter; an empty quality keeps its filter at 0 (the size filter can empty it).
    let torrents = all.filter { $0.playsAs != "direct" }
    #expect(!Rules.filters(torrents, in: s).contains { $0.filter == .direct })
    #expect(Rules.filters(torrents, in: s).first { $0.filter == .section("other") }?.count == 0)
}

@Test func aRowTheSectionsDoNotListSortsByItsQuality() throws {
    let s = try snapshot()
    let plugin = try JSONDecoder().decode(VersionRow.self, from: Data(row("p", "4K").utf8))
    #expect(Rules.section(plugin, in: s) == "uhd")
    let sd = try JSONDecoder().decode(VersionRow.self, from: Data(row("q", "SD").utf8))
    #expect(Rules.section(sd, in: s) == "hd")
    let web = try JSONDecoder().decode(VersionRow.self, from: Data(row("r", "WEB-DL").utf8))
    #expect(Rules.section(web, in: s) == "other")
}

@Test func thePanelOpensOnThePlayingQualityElseAll() throws {
    let s = try snapshot()
    let all = Rules.rows(s)
    #expect(Rules.opening(all, playing: "b", in: s) == .section("fhd"))
    #expect(Rules.opening(all, playing: "d", in: s) == .section("uhd"))
    // A key the list does not hold (a failover's source): All.
    #expect(Rules.opening(all, playing: "gone", in: s) == .all)
    #expect(Rules.opening(all, playing: nil, in: s) == .all)
}

@Test func theKeysLandOnThePlayingRow() throws {
    let s = try snapshot()
    let fhd = Rules.rows(.section("fhd"), Rules.rows(s), in: s)
    #expect(Rules.landing(fhd, playing: "b", filter: 2) == .row(1))
    #expect(Rules.landing(fhd, playing: "gone", filter: 2) == .row(0))
    #expect(Rules.landing([], playing: "b", filter: 2) == .filter(2))
}

@Test func theKeysMoveByRowFilterAndShowThem() {
    func move(_ from: Rules.Stop, _ key: Rules.Key, rows: Int = 3, show: Bool = true) -> Rules.Stop {
        Rules.move(from, key, filters: 6, rows: rows, show: show, selected: 2)
    }
    #expect(move(.row(1), .down) == .row(2))
    #expect(move(.row(1), .up) == .row(0))
    // Up from the first row to the filter on; Left and Right along the filters, held at their ends.
    #expect(move(.row(0), .up) == .filter(2))
    #expect(move(.filter(2), .left) == .filter(1))
    #expect(move(.filter(0), .left) == .filter(0))
    #expect(move(.filter(5), .right) == .filter(5))
    #expect(move(.filter(3), .down) == .row(0))
    // Down past the last row reaches Show them, and only when the foot shows.
    #expect(move(.row(2), .down) == .show)
    #expect(move(.row(2), .down, show: false) == .row(2))
    #expect(move(.show, .up) == .row(2))
    // An emptied filter: Down goes straight to Show them, Up from it back to the filter.
    #expect(move(.filter(1), .down, rows: 0) == .show)
    #expect(move(.show, .up, rows: 0) == .filter(2))
    // Left and Right do nothing on a row.
    #expect(move(.row(1), .left) == .row(1))
}

@Test func aQualityTheSizeFilterEmptiedSaysSo() throws {
    let s = try snapshot(hidden: fourKHidden)
    #expect(Rules.emptied(.section("uhd"), shown: 0, s) == "All 3 4K versions are over 10 GB")
    // One version: the pair's first form.
    let one = try snapshot(hidden: #"{"count": 1, "overBytes": 10737418240, "byQuality": {"uhd": 1, "fhd": 0, "hd": 0, "other": 0}, "direct": 0}"#)
    #expect(Rules.emptied(.section("uhd"), shown: 0, one) == "The 4K version is over 10 GB")
    // Rows listed, a quality the filter hid nothing of, All, or no filter at all: no line.
    #expect(Rules.emptied(.section("uhd"), shown: 1, s) == nil)
    #expect(Rules.emptied(.section("hd"), shown: 0, s) == nil)
    #expect(Rules.emptied(.all, shown: 0, s) == nil)
    #expect(Rules.emptied(.section("uhd"), shown: 0, try snapshot()) == nil)
}

@Test func theFootNamesTheCountAndTheCap() throws {
    // The count and the cap the filter used, never the profile's.
    #expect(Rules.foot(try snapshot(hidden: fourKHidden), cap: 5 * gb) == .hidden("3 versions over 10 GB are not listed"))
    #expect(Rules.foot(try snapshot(hidden: fourKHidden), cap: nil)?.lists == true)
    // Not listing them (false, or nil from an older core): the count, never the listed line.
    #expect(Rules.foot(try snapshot(hidden: fourKHidden, showing: false), cap: 5 * gb) == .hidden("3 versions over 10 GB are not listed"))
    let one = try snapshot(hidden: #"{"count": 1, "overBytes": 21474836480, "byQuality": {"uhd": 1, "fhd": 0, "hd": 0, "other": 0}, "direct": 0}"#)
    #expect(Rules.foot(one, cap: nil) == .hidden("1 version over 20 GB is not listed"))
    // Nothing hidden (the core sends no largerHidden then; an older one may send a count of 0): no foot.
    #expect(Rules.foot(try snapshot(), cap: 10 * gb) == nil)
    let none = try snapshot(hidden: #"{"count": 0, "overBytes": 10737418240, "byQuality": {"uhd": 0, "fhd": 0, "hd": 0, "other": 0}, "direct": 0}"#)
    #expect(Rules.foot(none, cap: 10 * gb) == nil)
    #expect(Rules.foot(nil, cap: 10 * gb) == nil)
}

/// While `showLarger` lists them (the core lifts the filter, so largerHidden is nil), the foot names the profile's cap
/// with Hide them, whose press sends false; Show them sends true.
@Test func whileTheyAreListedTheFootIsHideThem() throws {
    let listed = Rules.foot(try snapshot(showing: true), cap: 10 * gb)
    #expect(listed == .listed("Versions over 10 GB are listed"))
    #expect(listed?.lists == false)
    #expect(Rules.foot(try snapshot(hidden: fourKHidden, showing: true), cap: 2 * gb)?.line == "Versions over 2 GB are listed")
    // No cap to name (Any size, or the profile not read yet): no foot, never Hide them alone.
    #expect(Rules.foot(try snapshot(showing: true), cap: nil) == nil)
    #expect(Rules.Foot.hidden("x").lists && Rules.Foot.hidden("x").line == "x")
    #expect(StreamChoice.words.page.larger.hide == "Hide them")
}

@Test func aRowIsSaidInFullWithPlaying() throws {
    let all = Rules.rows(try snapshot())
    let pick = try #require(all.first { $0.key == "a" })
    #expect(Rules.sharedBy(pick).cell == "1,204")
    #expect(Rules.spoken(pick, playing: true) == "Best pick, 1080p, shared by 1,204 people, Starts quickly, 4 GB, Playing")
    let direct = try #require(all.first { $0.key == "e" })
    #expect(Rules.sharedBy(direct).cell == "Direct link")
    #expect(Rules.spoken(direct, playing: false) == "WEB-DL, Direct link, Starts quickly")
}

@Test func thePanelTakesItsShareOfTheScreen() {
    #expect(Rules.width(window: CGSize(width: 1920, height: 1080), form: .tv) == 1260)
    #expect(Rules.width(window: CGSize(width: 844, height: 390), form: .phone) == 640)
    #expect(Rules.width(window: CGSize(width: 390, height: 844), form: .phone) == 390)
    #expect(abs(Rules.width(window: CGSize(width: 1000, height: 700), form: .wide) - 620) < 0.001)
    #expect(Rules.width(window: CGSize(width: 2560, height: 1440), form: .wide) == 880)
    #expect(Rules.width(window: CGSize(width: 500, height: 700), form: .wide) == 500)
}

/// SwiftUI's wiring is not run here: these pin the lines that hand the rules to the player and the page.
@Test func everyWayIntoVersionsFromThePlayerOpensThePanel() throws {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let controls = try String(contentsOf: app.appending(path: "Player/PlayerControls.swift"), encoding: .utf8)
    // The Versions pill (and the TV's) opens the panel, never a menu of rows.
    #expect(controls.contains("Button(action: chooseVersion) { action(names.versions, \"layers\", currentQuality(snapshot), words: words) }"))
    #expect(controls.contains("Button(action: chooseVersion) { tvAction(names.versions, \"layers\", currentQuality(snapshot)) }"))
    #expect(!controls.contains("snapshot.rows.prefix(12)"))
    // Closing it gives the keys back to the pill.
    #expect(controls.contains(".onChange(of: versionsOpen) { _, open in if !open, KeyboardNavigation.on { Task { @MainActor in focus = .versions } } }"))
    let screen = try String(contentsOf: app.appending(path: "Player/PlayerScreen.swift"), encoding: .utf8)
    #expect(screen.contains("VersionsPanel(model: versions, heading: model.route.target.title, playingKey: model.playback?.key ?? model.route.key"))
    #expect(screen.contains("windowWidth: windowWidth, versionsOpen: showVersions)"))
    #expect(!screen.contains("VersionsScreen(model: versions, heading: model.route.target.title"))
    // The page and the panel show the same foot, and Show them is the core's showLarger.
    let page = try String(contentsOf: app.appending(path: "Versions/VersionsScreen.swift"), encoding: .utf8)
    #expect(page.contains("if let foot = VersionsPanelRules.foot(snapshot, cap: prefs?.snapshot?.streams.hideOverBytes) {\n                LargerFoot(foot: foot) { model.showLarger($0) }"))
    #expect(page.contains(".onAppear { if prefs == nil { prefs = LiveRecord(\"settings\", core: core) } }"))
    let panel = try String(contentsOf: app.appending(path: "Versions/VersionsPanel.swift"), encoding: .utf8)
    #expect(panel.contains("Button(lists ? words.page.larger.show : words.page.larger.hide) { model.showLarger(lists) }"))
    #expect(panel.contains("largerButton(lists: foot.lists)"))
    #expect(panel.contains("case .show: model.showLarger(foot?.lists ?? true)"))
    #expect(panel.contains("private var foot: Rules.Foot? { Rules.foot(snapshot, cap: cap) }"))
    #expect(screen.contains("cap: model.hideOverBytes, choose: { key in"))
    #expect(panel.contains("Button(foot.lists ? words.show : words.hide) { showLarger(foot.lists) }"))
    #expect(panel.contains(".accessibilityLabel(Rules.spoken(row, playing: playing))"))
    #expect(panel.contains("return Button { choose(row.key) } label: {"))
}
