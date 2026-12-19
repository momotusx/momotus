import Foundation
import Testing

// The subtitle menu the Subtitles pill opens (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2): its order, its
// search, the badges on a file, its states and the remote's and keyboard's moves.

private func sub(_ n: Int, _ lang: String, _ language: String, _ name: String) -> SubtitleTrack {
    SubtitleTrack(url: "http://127.0.0.1:1/sub/\(n).vtt", lang: lang, label: nil, source: "OpenSubtitles v3", forced: false,
                  hearingImpaired: false, language: language, languageName: name, name: "\(name) \(n)")
}

private let en1 = sub(1, "eng", "en", "English")
private let en2 = sub(2, "eng", "en", "English")
private let tr1 = sub(3, "tur", "tr", "Turkish")
private let de1 = sub(4, "ger", "de", "German")
private let fr1 = sub(5, "fre", "fr", "French")
private let all = TrackPicker.languages([en1, en2, tr1, de1, fr1], file: [])

@Test func theMenuListsEveryLanguageTheOneOnThenTheProfilesThenTheCores() {
    // No cap: the strip showed three or five; the menu lists all five.
    #expect(SubtitleMenuRules.languages(all, on: "de", preferred: ["fr", "tr"]).map(\.language) == ["de", "fr", "tr", "en"])
    #expect(SubtitleMenuRules.languages(all, on: nil, preferred: []).map(\.language) == ["en", "tr", "de", "fr"])
    // The second line's language is never listed for the first.
    let lines = TrackPicker.lineLanguages(.first, tracks: [en1, tr1], file: [], first: nil, second: "tr")
    #expect(SubtitleMenuRules.languages(lines, on: nil, preferred: ["tr"]).map(\.language) == ["en"])
}

@Test func aSearchLeavingOneLanguageOpensIt() {
    #expect(SubtitleMenuRules.shown(all, query: "ger").map(\.language) == ["de"])
    #expect(SubtitleMenuRules.searchOpens(SubtitleMenuRules.shown(all, query: "ger"), query: "ger") == "de")
    // Two results, or no search: nothing opens by itself.
    #expect(SubtitleMenuRules.searchOpens(Array(all.prefix(2)), query: "e") == nil)
    #expect(SubtitleMenuRules.searchOpens([all[2]], query: "  ") == nil)
    #expect(SubtitleMenuRules.shown(all, query: "xyz").isEmpty)
    #expect(SubtitleMenuRules.searchPrompt(5) == "Search 5 languages")
    #expect(SubtitleMenuRules.searchPrompt(1) == "Search 1 language")
}

/// A search that hides the open language closes it, and a focus on a row it hid goes to the search field, so
/// Back never aims at a row out of sight; a language the search keeps stays open, and the foot is always there.
@Test func aSearchThatHidesTheOpenLanguageClosesIt() {
    let none = SubtitleMenuRules.afterSearch(SubtitleMenuRules.shown(all, query: "xyz"), query: "xyz", open: "en", focus: .option(1))
    #expect(none.open == nil && none.focus == .search)
    let kept = SubtitleMenuRules.afterSearch(SubtitleMenuRules.shown(all, query: "e"), query: "e", open: "en", focus: .option(1))
    #expect(kept.open == "en" && kept.focus == .option(1))
    let one = SubtitleMenuRules.afterSearch(SubtitleMenuRules.shown(all, query: "ger"), query: "ger", open: "en", focus: .language("en"))
    #expect(one.open == "de" && one.focus == .search)
    let foot = SubtitleMenuRules.afterSearch([], query: "xyz", open: "en", focus: .all)
    #expect(foot.open == nil && foot.focus == .all)
}

@Test func aLanguageOpensInPlaceClosingTheOneOpen() {
    #expect(SubtitleMenuRules.toggle(open: nil, "en") == "en")
    #expect(SubtitleMenuRules.toggle(open: "tr", "en") == "en")
    #expect(SubtitleMenuRules.toggle(open: "en", "en") == nil)
    // Its files follow its row, the file's own first, then the core's.
    var english = all[0]
    english.file = [TrackPicker.FileTrack(index: 2, name: "English", language: "en")]
    #expect(SubtitleMenuRules.order([english, all[1]], open: "en", search: true)
        == [.search, .off, .language("en"), .option(TrackPicker.fileRow + 2), .option(0), .option(1), .language("tr")])
    #expect(SubtitleMenuRules.order([english], open: nil, search: false) == [.off, .language("en")])
}

@Test func aFilesBadgesComeInTheMenusOrder() {
    let w = StreamChoice.words.player.menu.badges
    var t = SubtitleTrack(url: en1.url, lang: "eng", label: nil, source: en1.source, forced: true, hearingImpaired: true,
                          language: "en", languageName: "English", name: "CAKES")
    t.hashMatch = true
    t.fits = true
    t.sameSource = "web"
    t.timing = SubtitleTiming(ratio: 1, offsetMs: -1200)
    // Same source never beside Matches this file.
    #expect(SubtitleMenuRules.badges(t, atRest: true).map(\.text)
        == [w.matchesFile, w.sameGroup, w.timingAdjusted, w.hearingImpaired, w.forced])
    t.hashMatch = nil
    #expect(SubtitleMenuRules.badges(t, atRest: true).map(\.text)
        == [w.sameGroup, "Same source, WEB", w.timingAdjusted, w.hearingImpaired, w.forced])
    // A ratio reads Converted from its fps; away from its rest the timing badge goes.
    t.timing = SubtitleTiming(ratio: 25 / (24000.0 / 1001), offsetMs: 0)
    #expect(SubtitleMenuRules.badges(t, atRest: true).map(\.text).contains("Converted from 25 fps"))
    #expect(!SubtitleMenuRules.badges(t, atRest: false).map(\.text).contains("Converted from 25 fps"))
    // Matches this file is the white one; the rest are tinted or muted words.
    var m = en1
    m.hashMatch = true
    #expect(SubtitleMenuRules.badges(m, atRest: true) == [.init(text: w.matchesFile, tone: .strong, glyph: "circle-check")])
    #expect(SubtitleMenuRules.badges(en1, atRest: true).isEmpty)
    #expect(StreamChoice.words.player.menu.families["disc"] == "BluRay")
}

@Test func aFileIsReadWithEveryBadge() {
    var t = en1
    t.hashMatch = true
    #expect(SubtitleMenuRules.spoken("CAKES, WEB-DL 1080p", SubtitleMenuRules.badges(t, atRest: true))
        == "CAKES, WEB-DL 1080p, Matches this file")
    #expect(SubtitleMenuRules.spoken("RARBG", []) == "RARBG")
}

@Test func theMenuSaysWhileTheCoreStillLooksAndOnceItFoundNone() {
    #expect(SubtitleMenuRules.state(languages: 3, pending: true, ready: true) == .list)
    #expect(SubtitleMenuRules.state(languages: 0, pending: true, ready: true) == .looking)
    #expect(SubtitleMenuRules.state(languages: 0, pending: false, ready: false) == .looking)
    #expect(SubtitleMenuRules.state(languages: 0, pending: false, ready: true) == .none)
    let menu = StreamChoice.words.player.menu
    #expect([menu.stillLooking, menu.none, menu.noMatch, menu.allOptions]
        == ["Still looking for subtitles", "No subtitles for this title", "No language matches", "All subtitle options"])
}

@Test func theMenuOpensOnTheFileOnWithItsLanguageOpen() {
    let on = SubtitleMenuRules.landing(all, subtitle: en2, fileIndex: nil)
    #expect(on.open == "en" && on.row == .option(1))
    let off = SubtitleMenuRules.landing(all, subtitle: nil, fileIndex: nil)
    #expect(off.open == nil && off.row == .off)
}

@Test func theRemoteAndTheKeysMoveByRowThenAlongTheFoot() {
    let order = SubtitleMenuRules.order(all, open: "en", search: true)
    let foot = SubtitleMenuRules.foot(style: true, second: true)
    #expect(foot == [.style, .second, .all])
    #expect(SubtitleMenuRules.foot(style: false, second: false) == [.all])
    let key = { (k: SubtitleMenuRules.Key, at: SubtitleMenuRules.Row?) in
        SubtitleMenuRules.key(k, focus: at, order: order, foot: foot, languages: all, open: "en")
    }
    // Up and Down by row; Up from the first row stays on the search field.
    #expect(key(.down, .off) == .focus(.language("en")))
    #expect(key(.up, .off) == .focus(.search))
    #expect(key(.up, .search) == .focus(.search))
    // Down from the last row into the foot, Left and Right along it, Up back to the last row.
    #expect(key(.down, order.last) == .focus(.style))
    #expect(key(.right, .style) == .focus(.second) && key(.right, .all) == .none && key(.left, .second) == .focus(.style))
    #expect(key(.up, .second) == .focus(.language("fr")))
    // Left and Right are the search field's.
    #expect(key(.left, .search) == .none)
    // OK: a language opens or closes, a file turns on, Off turns off, a foot row is pressed.
    #expect(key(.enter, .language("tr")) == .toggle("tr"))
    #expect(key(.enter, .option(1)) == .turnOn(.track(en2)))
    #expect(key(.enter, .off) == .off)
    #expect(key(.enter, .all) == .press(.all))
    // Back closes the open language, then the menu.
    #expect(key(.back, .option(0)) == .closeLanguage("en"))
    #expect(SubtitleMenuRules.key(.back, focus: .off, order: order, foot: foot, languages: all, open: nil) == .close)
}

@Test func theSubtitlesPillOpensTheMenuOnEveryForm() throws {
    let player = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player")
    let controls = try String(contentsOf: player.appending(path: "PlayerControls.swift"), encoding: .utf8)
    // The Mac, iPad and iPhone: a popover on the pill, anchored on the iPhone too; tvOS: the panel over the bar.
    let pill = try body(of: "private func subtitlesPill(", in: controls)
    #expect(pill.contains(".popover(isPresented: Binding(get: { model.strip == .subtitles }"))
    #expect(pill.contains(".presentationCompactAdaptation(.popover)"))
    #expect(wired(controls, "if model.strip == .subtitles, picker == nil { subtitleMenu"))
    #expect(try body(of: "private var tvActions: some View", in: controls).contains("Button { toggle(.subtitles) }"))
    // All subtitle options and Second line open today's full picker on their line.
    #expect(try body(of: "private func allOptions(", in: controls).contains("model.pickerLine = second ? .second : .first"))
    // The Style row has no Background left.
    let strip = try String(contentsOf: player.appending(path: "PlayerStrip.swift"), encoding: .utf8)
    #expect(!strip.contains("SubtitleBackground") && !strip.contains("bar.background"))
}

/// The shots' player (ShotTests/ShotTests.swift) decodes: the menu tests' five subtitles, the first with its badges.
@Test func theShotsPlaybackFixtureDecodes() throws {
    let p = try JSONDecoder().decode(PlaybackSnapshot.self, from: Data(PanelFixtures.playback().utf8))
    #expect(p.subtitles.map(\.language) == ["en", "en", "tr", "de", "fr"])
    #expect(p.subtitles[0].hashMatch == true && p.url == nil)
}

/// Seen in the shots: a phone held across left the languages no room under the foot, an upright phone is narrower than
/// the menu, and the badges cut a file's name to "En...1".
@Test func theMenuFitsAPhoneAndKeepsAFilesName() throws {
    let player = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player")
    let menu = try String(contentsOf: player.appending(path: "SubtitleMenuPanel.swift"), encoding: .utf8)
    #expect(menu.contains("private var compact: Bool { maxHeight < 400 }"))
    #expect(menu.contains("if !compact { footRule; footView }"))
    #expect(wired(menu, "if compact { footRule.padding(.vertical, 6) footView"))
    #expect(menu.contains(".frame(width: min(menuWidth, maxWidth))"))
    #expect(menu.contains("HStack(spacing: 8) { name.fixedSize(); Spacer(minLength: 8); marks }"))
    let controls = try String(contentsOf: player.appending(path: "PlayerControls.swift"), encoding: .utf8)
    #expect(controls.contains("maxWidth: windowWidth > 0 ? windowWidth - 2 * Theme.Space.m : .infinity,"))
}

/// The menu's words, targets and focus: every word the shared words' (2.7), 44 pt targets on iOS (W8), the TV's focus on
/// the file on once its row is drawn (W5), and the iPhone's full picker opening after the popover went (W3).
@Test func theMenuSaysSharedWordsAndKeepsItsTargets() throws {
    let player = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player")
    let menu = try String(contentsOf: player.appending(path: "SubtitleMenuPanel.swift"), encoding: .utf8)
    // The steps keep their signed value, as the full picker's (theFullPickersTimingIsASignedValue).
    for said in ["\"Timing", "\"Reset\"", "\"Clear the search\""] { #expect(!menu.contains(said), "\(said) written in code") }
    #expect(menu.contains(".accessibilityLabel(w.menu.clearSearch)"))
    #expect(StreamChoice.words.player.menu.clearSearch == "Clear the search")
    #expect(menu.contains("Text(\"\\(bar.names.timing) \\(PlayerLayout.delayText(model.subtitleDelay))\")"))
    #expect(menu.contains("Label(bar.reset, glyph: \"rotate-ccw\")"))
    let field = try body(of: "private var searchField: some View", in: menu)
    #expect(field.contains(".frame(minHeight: Theme.minTarget)"))
    #expect(field.contains("Glyph(\"x\", size: 13).frame(minWidth: Theme.minTarget, minHeight: Theme.minTarget, alignment: .trailing)"))
    #expect(menu.contains("Task { @MainActor in focus = landing.row }"))
    let controls = try String(contentsOf: player.appending(path: "PlayerControls.swift"), encoding: .utf8)
    #expect(try body(of: "private func allOptions(second: Bool)", in: controls).contains("if Self.phone { afterMenu = .subtitles }"))
    #expect(controls.contains(".onDisappear(perform: openAfterMenu)"))
}
