import AppKit
import Foundation
import SwiftUI
import Testing

// Offline downloads on Apple (plans/offline-downloads.md 3.1 to 3.9, 4.13, 5, 6.3): the control's words, equal to
// Android's DownloadCopyTest and the web's download.test.ts; the keeper's reducer; the network report; the view
// as a real core sends it.

private func badge(_ state: DownloadState, _ reason: DownloadReason? = nil, progress: Double? = nil) -> DownloadBadge {
    DownloadBadge(id: "d1", state: state, reason: reason, mobileData: false, progress: progress, bytesTotal: 2_000_000_000)
}

/// What a control shows, as one value: glyph, label, spoken word, value, ring, items, hint.
private struct Shown: Equatable {
    let glyph: DownloadGlyph
    let label: String
    let spoken: String
    let value: String?
    let ring: Double?
    let items: [DownloadItem]
    let hint: String?

    init(_ glyph: DownloadGlyph, _ label: String, _ spoken: String, _ value: String?, _ ring: Double?, _ items: [DownloadItem], _ hint: String?) {
        (self.glyph, self.label, self.spoken, self.value, self.ring, self.items, self.hint) = (glyph, label, spoken, value, ring, items, hint)
    }

    init(_ c: DownloadControl) {
        self.init(c.glyph, c.label, c.spoken, c.value, c.ring, c.items, c.hint)
    }
}

private let hint = "Shows download options"

@Test func everyStateGivesItsGlyphLabelSpokenWordValueRingAndMenu() {
    #expect(Shown(DownloadCopy.control(nil)) == Shown(.download, "Download", "Download", nil, nil, [], nil))
    #expect(Shown(DownloadCopy.control(badge(.queued))) == Shown(.clock, "Queued", "Queued", nil, 0, [.another, .cancel], hint))
    #expect(Shown(DownloadCopy.control(badge(.running, progress: 0.45))) == Shown(.stop, "45%", "Downloading", "45 percent", 0.45, [.pause, .another, .cancel], hint))
    // No size yet: the word, an empty ring, no value.
    #expect(Shown(DownloadCopy.control(badge(.running))) == Shown(.stop, "Downloading", "Downloading", nil, 0, [.pause, .another, .cancel], hint))
    #expect(Shown(DownloadCopy.control(badge(.paused, progress: 0.3))) == Shown(.pause, "Paused", "Paused", "30 percent", 0.3, [.resume, .another, .cancel], hint))
    #expect(Shown(DownloadCopy.control(badge(.done, progress: 1))) == Shown(.check, "Downloaded", "Downloaded", nil, nil, [.play, .another, .delete], hint))
    #expect(Shown(DownloadCopy.control(badge(.failed, .source))) == Shown(.alert, "Couldn't download", "Couldn't download", nil, nil, [.retry, .another, .cancel], hint))
    #expect(Shown(DownloadCopy.control(badge(.missing))) == Shown(.alert, "Download again", "Download again", nil, nil, [.again, .remove], hint))
    // A state from a newer core can still be cancelled.
    #expect(Shown(DownloadCopy.control(badge(.unknown))) == Shown(.clock, "Waiting", "Waiting", nil, 0, [.cancel], hint))
}

@Test func aWaitingDownloadSaysItsReasonAndOnlyWiFiAndLowDataOfferMobileData() {
    let cases: [(DownloadReason, DownloadGlyph, String, [DownloadItem])] = [
        (.wifi, .wifiOff, "Waiting for Wi-Fi", [.mobileData, .another, .cancel]),
        (.lowData, .wifiOff, "Waiting: Low Data Mode is on", [.mobileData, .another, .cancel]),
        (.network, .wifiOff, "Waiting for a connection", [.another, .cancel]),
        (.playing, .clock, "Paused while you watch", [.another, .cancel]),
        (.app, .clock, "Opens again when you return to Momotus", [.another, .cancel]),
    ]
    for (reason, glyph, label, items) in cases {
        let control = DownloadCopy.control(badge(.waiting, reason, progress: 0.2))
        #expect(control.glyph == glyph && control.label == label && control.items == items, "\(reason)")
        #expect(control.spoken == control.label)
        #expect(control.value == "20 percent")
        #expect(control.hint == hint)
    }
}

// The owner's rule: never a storage warning. A download waiting for room reads "Waiting" with the clock and no
// detail line (no "Not enough space", no "Needs X more").
@Test func aDownloadWaitingForSpaceReadsWaitingWithTheClockAndNoDetail() {
    let control = DownloadCopy.control(badge(.waiting, .space, progress: 0.2))
    #expect(control.label == "Waiting")
    #expect(control.spoken == "Waiting")
    #expect(control.glyph == .clock)
    #expect(control.detail == nil)
    #expect(control.items == [.another, .cancel])
    #expect(DownloadCopy.waiting(.space) == "Waiting")
}

@Test func theReasonInFullSitsOverTheMenu() {
    #expect(DownloadCopy.control(badge(.waiting, .wifi)).detail == "Download on Wi-Fi only is on, and this network uses mobile data.")
    #expect(DownloadCopy.control(badge(.waiting, .network)).detail == "It goes on by itself when the connection comes back.")
    #expect(DownloadCopy.control(badge(.waiting, .playing)).detail == "It goes on by itself when playback ends.")
    #expect(DownloadCopy.control(badge(.missing)).detail == "The downloaded file is no longer on this device.")
    let failures = [DownloadReason.noVersion, .source, .retries, .notVideo].map { DownloadCopy.control(badge(.failed, $0)).detail }
    #expect(failures == [
        "No version of this one can be downloaded", "The source stopped answering",
        "The download was interrupted too many times", "The file wasn't a video",
    ])
}

@Test func eachItemSendsItsOpAndMobileDataReleasesAWaitingOne() {
    func op(_ item: DownloadItem) -> String? { DownloadCopy.op(item).map { "\($0.op.rawValue)\($0.mobileData ? "+mobile" : "")" } }
    #expect(op(.pause) == "downloadPause")
    #expect(op(.resume) == "downloadResume")
    for gone in [DownloadItem.cancel, .delete, .remove] { #expect(op(gone) == "downloadRemove") }
    #expect(op(.retry) == "downloadRetry")
    #expect(op(.again) == "downloadRetry")
    #expect(op(.mobileData) == "downloadRetry+mobile")
    for elsewhere in [DownloadItem.start, .choose, .another, .play] { #expect(op(elsewhere) == nil) }
    #expect(DownloadItem.allCases.map(\.label) == [
        "Download", "Choose a version to download", "Pause download", "Resume download", "Cancel download", "Delete download",
        "Play", "Try again", "Choose another version", "Download now on mobile data", "Download again", "Remove",
    ])
}

@Test func theSeriesMenuCountsAiredEpisodesAndSaysWhereTheSeasonStands() {
    let series = GroupDownload(seasons: 3, episodes: 28, downloaded: 0, active: 0)
    #expect(DownloadCopy.seriesMenu(season: 1, group: GroupDownload(seasons: 1, episodes: 12, downloaded: 0, active: 0), series: series) == [
        GroupItem(label: "Download Season 1 (12 episodes)", act: .downloadSeason),
        GroupItem(label: "Download every season (3 seasons, 28 episodes)", act: .downloadSeries),
    ])
    // Some of the season already kept: the rest, and its delete.
    #expect(DownloadCopy.seriesMenu(season: 1, group: GroupDownload(seasons: 1, episodes: 12, downloaded: 11, active: 0),
                                    series: GroupDownload(seasons: 3, episodes: 28, downloaded: 11, active: 0)) == [
        GroupItem(label: "Download Season 1 (1 episode)", act: .downloadSeason),
        GroupItem(label: "Delete Season 1 downloads", act: .deleteSeason),
        GroupItem(label: "Download every season (3 seasons, 28 episodes)", act: .downloadSeries),
    ])
    #expect(DownloadCopy.seriesMenu(season: 2, group: GroupDownload(seasons: 1, episodes: 8, downloaded: 8, active: 3), series: series).first
        == GroupItem(label: "Downloading Season 2", act: .status))
    #expect(DownloadCopy.seriesMenu(season: 2, group: GroupDownload(seasons: 1, episodes: 8, downloaded: 8, active: 0), series: series).first
        == GroupItem(label: "Season 2 downloaded", act: .status))
    // One season, or everything kept: no "every season".
    let one = GroupDownload(seasons: 1, episodes: 8, downloaded: 0, active: 0)
    #expect(DownloadCopy.seriesMenu(season: 1, group: one, series: one) == [GroupItem(label: "Download Season 1 (8 episodes)", act: .downloadSeason)])
    // Deleting a season asks first, in a series delete's words; nothing else in the menu does (review r1 M5).
    #expect(DownloadCopy.asksFirst(.deleteSeason))
    #expect(!DownloadCopy.asksFirst(.downloadSeason) && !DownloadCopy.asksFirst(.downloadSeries) && !DownloadCopy.asksFirst(.status))
    #expect(DownloadCopy.deleteSeries(8, "Severance") == "Delete 8 downloaded episodes of Severance?")
    // The action-row control always opens the menu.
    #expect(DownloadCopy.seriesControl(nil).label == "Download" && DownloadCopy.seriesControl(nil).hint == hint)
    #expect(DownloadCopy.seriesControl(GroupDownload(seasons: 3, episodes: 28, downloaded: 4, active: 2)).label == "Downloading")
    #expect(DownloadCopy.seriesControl(GroupDownload(seasons: 3, episodes: 28, downloaded: 4, active: 0)).glyph == .check)
}

@Test func theDownloadsScreensLines() {
    let gb: Int64 = 1 << 30
    #expect(DownloadCopy.storage(DownloadStorage(downloadsBytes: Int64(12.4 * Double(gb)), freeBytes: 48 * gb, neededBytes: nil))
        == "Downloads use 12.4 GB \u{B7} 48 GB free on this device")
    #expect(DownloadCopy.storage(DownloadStorage(downloadsBytes: 300 << 20, freeBytes: nil, neededBytes: nil)) == "Downloads use 300 MB")
    // A download waiting for room never turns the line into a warning.
    #expect(DownloadCopy.storage(DownloadStorage(downloadsBytes: 300 << 20, freeBytes: 1 << 30, neededBytes: 2 * gb))
        == "Downloads use 300 MB \u{B7} 1 GB free on this device")
    #expect(DownloadCopy.ofTotal(Int64(1.2 * Double(gb)), Int64(2.1 * Double(gb))) == "1.2 of 2.1 GB")
    #expect(DownloadCopy.ofTotal(300 << 20, Int64(2.1 * Double(gb))) == "300 MB of 2.1 GB")
    #expect(DownloadCopy.left(330) == "6 min left")
    #expect(DownloadCopy.left(3_900) == "1 h 5 min left")
    #expect(DownloadCopy.left(20) == "Less than a minute left")
    let row = DownloadRow(
        id: "d1", kind: "series", itemId: "tt1", videoId: "tt1:1:3", season: 1, episode: 3, name: "Severance", episodeTitle: "In Perpetuity",
        poster: nil, still: nil, runtime: "52 min", released: nil, state: .running, reason: nil, mobileData: false,
        bytesDone: Int64(1.2 * Double(gb)), bytesTotal: Int64(2.1 * Double(gb)), speedBps: nil, etaSecs: 330, quality: "1080p")
    #expect(DownloadCopy.progressLine(row) == "1.2 of 2.1 GB \u{B7} 6 min left")
    let waiting = DownloadRow(
        id: "d1", kind: "series", itemId: "tt1", videoId: "tt1:1:3", season: 1, episode: 3, name: "Severance", episodeTitle: "In Perpetuity",
        poster: nil, still: nil, runtime: "52 min", released: nil, state: .waiting, reason: .wifi, mobileData: false,
        bytesDone: Int64(1.2 * Double(gb)), bytesTotal: Int64(2.1 * Double(gb)), speedBps: nil, etaSecs: 330, quality: "1080p")
    #expect(DownloadCopy.progressLine(waiting) == "1.2 of 2.1 GB \u{B7} Waiting for Wi-Fi")
    // A failed one says why, never a size.
    let failed = DownloadRow(
        id: "d1", kind: "series", itemId: "tt1", videoId: "tt1:1:3", season: 1, episode: 3, name: "Severance", episodeTitle: "In Perpetuity",
        poster: nil, still: nil, runtime: "52 min", released: nil, state: .failed, reason: .source, mobileData: false,
        bytesDone: 1024, bytesTotal: nil, speedBps: nil, etaSecs: nil, quality: "1080p")
    #expect(DownloadCopy.progressLine(failed) == "Couldn't download \u{B7} The source stopped answering")
    #expect(DownloadCopy.episodeName(row) == "E3 In Perpetuity")
    #expect(DownloadCopy.episodeLine(row) == "52 min \u{B7} 2.1 GB")
    let film = DownloadTitle(itemId: "tt2", kind: "movie", name: "Sintel", poster: nil, count: 1, bytes: Int64(2.1 * Double(gb)), rows: [row])
    #expect(DownloadCopy.titleLine(film) == "1080p \u{B7} 2.1 GB")
    let show = DownloadTitle(itemId: "tt2", kind: "series", name: "Severance", poster: nil, count: 4, bytes: Int64(2.1 * Double(gb)), rows: [row])
    #expect(DownloadCopy.titleLine(show) == "4 episodes \u{B7} 2.1 GB")
    #expect(DownloadCopy.deleteSeries(4, "Severance") == "Delete 4 downloaded episodes of Severance?")
    #expect(DownloadCopy.deleteSeries(1, "Severance") == "Delete 1 downloaded episode of Severance?")
    #expect(DownloadCopy.deleteSeries(0, "Severance") == "Delete the downloads of Severance?")
    #expect(DownloadCopy.deleteAll(12 * gb) == "Delete all downloads on this device? 12 GB")
    // The subtitles kept with it, by English names, once each.
    #expect(DownloadCopy.subtitlesLine(["en", "tr", "en", "pt-BR"]) == "Subtitles: English, Turkish, Portuguese (Brazil)")
    #expect(DownloadCopy.subtitlesLine([]) == nil)
    #expect(DownloadCopy.subtitlesLine(nil) == nil)
    // A Downloads row's control names what it is for (review r1 m8).
    #expect(DownloadCopy.spoken(DownloadCopy.control(badge(.done)), for: "Severance E3 In Perpetuity") == "Downloaded, Severance E3 In Perpetuity")
    #expect(DownloadCopy.spoken(DownloadCopy.control(badge(.done)), for: nil) == "Downloaded")
    // An episode card's spoken value gains the state.
    #expect(DownloadCopy.spokenState(badge(.done)) == "Downloaded")
    #expect(DownloadCopy.spokenState(badge(.running, progress: 0.45)) == "Downloading, 45 percent")
    #expect(DownloadCopy.spokenState(nil) == nil)
}

@Test func theOtherWordsAreTheSharedOnes() {
    #expect(DownloadCopy.emptyTitle == "Nothing downloaded yet")
    #expect(DownloadCopy.emptyBody == "Download movies and episodes to watch them without a connection.")
    #expect(DownloadCopy.offline == "You're offline. Your downloads still play.")
    #expect(DownloadCopy.offlineAction == "Go to Downloads")
    #expect(DownloadCopy.titleOffline == "Showing what's downloaded")
    #expect(DownloadCopy.smartLine == "When you finish a downloaded episode, the next one downloads and the one you watched is deleted.")
    #expect(DownloadCopy.pick == "Pick the version to keep on this device")
    #expect(DownloadCopy.pickAction == "Download this version")
    // Every glyph and item icon is in the catalog.
    let catalog = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Resources/Icons.xcassets")
    let glyphs: [DownloadGlyph] = [.download, .stop, .pause, .wifiOff, .clock, .check, .alert]
    for name in glyphs.map(\.asset) + DownloadItem.allCases.map(\.glyph) {
        #expect(FileManager.default.fileExists(atPath: catalog.appending(path: "\(name).imageset").path), "\(name)")
    }
}

// TV forms show none of it; a kids profile sees and plays, with no control and no items.
@Test func tvFormsShowNoDownloadsAndKidsGetNoControl() {
    #expect(!DownloadGate.shows(tv: true))
    #expect(!DownloadGate.controls(tv: true, kids: false))
    #expect(DownloadGate.shows(tv: false))
    #expect(DownloadGate.controls(tv: false, kids: false))
    #expect(!DownloadGate.controls(tv: false, kids: true))
    // This build is a Mac: the gate opens here.
    #expect(!DownloadGate.tv)
}

@Test func tvOSCompilesNoDownloadUI() throws {
    // Every screen file of downloads is inside `#if !os(tvOS)`, as the keeper is.
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    for file in ["Downloads/DownloadKeeper.swift", "Downloads/DownloadControlView.swift", "Downloads/DownloadsScreen.swift", "Settings/DownloadsSettings.swift"] {
        let text = try String(contentsOf: app.appending(path: file), encoding: .utf8)
        let first = text.split(separator: "\n").first { !$0.hasPrefix("//") && !$0.isEmpty }
        #expect(first == "#if !os(tvOS)", "\(file)")
    }
}

// MARK: The keeper (plans/offline-downloads.md 5)

private func facts(left: Int, done: Set<String> = [], bytes: (Int64, Int64) = (0, 0), title: String? = "Severance") -> KeeperFacts {
    KeeperFacts(left: left, bytesDone: bytes.0, bytesTotal: bytes.1, title: title, done: done)
}

private func submits(_ effects: [KeeperEffect]) -> Int {
    effects.filter { if case .submit = $0 { true } else { false } }.count
}

@Test func oneTaskPerQueueAndASecondTapGrowsItsTotal() throws {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 0)))
    let first = keeper.on(.userAction)
    #expect(submits(first) == 1)
    guard case .submit(let started)? = first.first(where: { if case .submit = $0 { true } else { false } }) else { Issue.record("no submit"); return }
    _ = keeper.on(.facts(facts(left: 1, bytes: (0, 100))))
    // A second tap while it runs: no second task, a bigger total.
    let second = keeper.on(.userAction)
    #expect(submits(second) == 0)
    let grown = second.compactMap { if case .progress(let p) = $0 { p } else { nil } }
    #expect(grown.count == 1)
    #expect((grown.first?.total ?? 0) > started.total)
    #expect(grown.first?.subtitle.hasPrefix("1 of 2") == true)
    // The core counts it: the system sees both, then the first done.
    let counted = keeper.on(.facts(facts(left: 1, done: ["a"], bytes: (50, 100))))
    let shown = counted.compactMap { if case .progress(let p) = $0 { p } else { nil } }.first
    #expect(shown?.title == "Downloading Severance")
    #expect(shown?.subtitle == "2 of 2 \u{B7} 50%")
    // Both adds answered while the queue still runs (review r4 N11).
    _ = keeper.on(.answered)
    _ = keeper.on(.answered)
    // The queue empties: the task ends, once.
    #expect(keeper.on(.facts(facts(left: 0, done: ["a", "b"]))).contains(.end(success: true)))
    #expect(!keeper.on(.facts(facts(left: 0, done: ["a", "b"]))).contains(.end(success: true)))
    // A tap after that starts a new one.
    #expect(submits(keeper.on(.userAction)) == 1)
}

// A snapshot already on its way when the user tapped (nothing running yet) never ends the task the tap
// submitted; the core counting the add does, and so does `settle` when the core counted nothing (review r1 m1).
@Test func aStaleSnapshotAroundATapKeepsTheTask() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 0)))
    #expect(submits(keeper.on(.userAction)) == 1)
    #expect(!keeper.on(.facts(facts(left: 0))).contains(.end(success: true)))
    #expect(keeper.task)
    let counted = keeper.on(.facts(facts(left: 1)))
    #expect(counted.contains { if case .progress = $0 { true } else { false } })
    _ = keeper.on(.answered)
    #expect(keeper.on(.facts(facts(left: 0, done: ["a"]))).contains(.end(success: true)))
    // A tap that adds nothing: the task goes at `settle`.
    #expect(submits(keeper.on(.userAction)) == 1)
    #expect(!keeper.on(.facts(facts(left: 0, done: ["a"]))).contains(.end(success: true)))
    #expect(keeper.on(.settle).contains(.end(success: true)))
    #expect(!keeper.task)
    // With work running, `settle` leaves the task alone.
    _ = keeper.on(.userAction)
    _ = keeper.on(.facts(facts(left: 1)))
    #expect(!keeper.on(.settle).contains(.end(success: true)))
}

@Test func expirationSendsDownloadsAllowedFalse() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 2)))
    _ = keeper.on(.userAction)
    // Held by the task, the downloads go on in the background.
    #expect(!keeper.on(.background).contains(.allowed(false, reason: "app")))
    let expired = keeper.on(.expired)
    #expect(expired.contains(.end(success: false)))
    #expect(expired.contains(.allowed(false, reason: "app")))
    // Back in front, they may run again.
    #expect(keeper.on(.foreground).contains(.allowed(true, reason: nil)))
}

// An expiry with the app in front (the user cancels the system's progress item): the task ends and the
// downloads go on while the app is open; leaving the app holds them (review r1 m2).
@Test func anExpiryInTheForegroundEndsTheTaskAndDownloadsGoOn() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 2)))
    _ = keeper.on(.userAction)
    let expired = keeper.on(.expired)
    #expect(expired.contains(.end(success: false)))
    #expect(!expired.contains(.allowed(false, reason: "app")))
    #expect(keeper.on(.background).contains(.allowed(false, reason: "app")))
}

// An iPad window going away while another is in front does not hold the downloads (review r1 m7).
@Test func onlyTheLastWindowLeavingHoldsDownloads() throws {
    #expect(KeeperLogic.appLeft(windowsInFront: 0))
    #expect(!KeeperLogic.appLeft(windowsInFront: 1))
    #expect(!KeeperLogic.appLeft(windowsInFront: 2))
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let events = try String(contentsOf: app.appending(path: "App/SystemEvents.swift"), encoding: .utf8)
    #expect(events.contains("if KeeperLogic.appLeft(windowsInFront: Self.windowsInFront) { downloads?.handle(.background) }"))
}

@Test func belowIOS26TheBackgroundHoldsDownloads() {
    var keeper = KeeperLogic(platform: .foreground)
    _ = keeper.on(.facts(facts(left: 1)))
    // No continued task there: a tap submits nothing.
    #expect(submits(keeper.on(.userAction)) == 0)
    #expect(keeper.on(.background).contains(.allowed(false, reason: "app")))
    #expect(keeper.on(.foreground).contains(.allowed(true, reason: nil)))
    // Without a task the background holds them on iOS 26 too.
    var later = KeeperLogic(platform: .continued)
    _ = later.on(.facts(facts(left: 1)))
    #expect(later.on(.background).contains(.allowed(false, reason: "app")))
}

@Test func theMacActivityBeginsAndEndsWithActiveDownloads() {
    var keeper = KeeperLogic(platform: .mac)
    #expect(!keeper.on(.facts(facts(left: 0))).contains(.beginActivity))
    let started = keeper.on(.facts(facts(left: 2, bytes: (25, 100))))
    #expect(started.contains(.beginActivity))
    #expect(started.contains(.dock(0.25)))
    // Once, while they run.
    #expect(!keeper.on(.facts(facts(left: 1, bytes: (50, 100)))).contains(.beginActivity))
    let ended = keeper.on(.facts(facts(left: 0)))
    #expect(ended.contains(.endActivity))
    #expect(ended.contains(.dock(nil)))
    // The Mac never holds them, not even in the background, and Quit asks only while they run.
    #expect(!keeper.on(.background).contains(.allowed(false, reason: "app")))
    #expect(submits(keeper.on(.userAction)) == 0)
    #expect(!KeeperLogic.asksBeforeQuit(facts(left: 0)))
    #expect(KeeperLogic.asksBeforeQuit(facts(left: 1)))
}

// The Dock tile redraws when the bar moves a percent or more, not on every snapshot (review r1 m9).
@Test func theDockRedrawsOnlyForAVisibleMove() {
    var keeper = KeeperLogic(platform: .mac)
    #expect(keeper.on(.facts(facts(left: 1, bytes: (100, 1000)))).contains(.dock(0.1)))
    #expect(!keeper.on(.facts(facts(left: 1, bytes: (105, 1000)))).contains { if case .dock = $0 { true } else { false } })
    #expect(keeper.on(.facts(facts(left: 1, bytes: (120, 1000)))).contains(.dock(0.12)))
    #expect(keeper.on(.facts(facts(left: 0))).contains(.dock(nil)))
}

@Test func downloadsAllowedGoesOnEveryChangeEveryMinuteAndAtForeground() {
    var keeper = KeeperLogic(platform: .continued)
    #expect(keeper.on(.facts(facts(left: 1))) == [.allowed(true, reason: nil)])
    // The same again: nothing new to say.
    #expect(keeper.on(.facts(facts(left: 1, bytes: (5, 10)))) == [])
    #expect(keeper.on(.facts(facts(left: 2))) == [.allowed(true, reason: nil)])
    #expect(keeper.on(.minute) == [.allowed(true, reason: nil)])
    #expect(keeper.on(.foreground) == [.allowed(true, reason: nil)])
    _ = keeper.on(.facts(facts(left: 0)))
    // Nothing runs: the minute says nothing.
    #expect(keeper.on(.minute) == [])
}

// A locked session's snapshot lists nothing done: the last unlocked done set stays, so the batch never rebases on
// an empty set and nothing reads as newly finished after the unlock (review r2).
@Test func aLockedSnapshotKeepsTheLastDoneSet() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 2, done: ["a"])))
    _ = keeper.on(.userAction)
    var locked = facts(left: 2, done: [], title: nil)
    locked.locked = true
    let during = keeper.on(.facts(locked))
    #expect(keeper.current?.done == ["a"])
    #expect(during.contains { if case .progress(let p) = $0 { p.subtitle.hasPrefix("1 of 2") } else { false } })
    // Unlocked again: the one done since the tap counts once.
    let after = keeper.on(.facts(facts(left: 1, done: ["a", "b"])))
    #expect(after.contains { if case .progress(let p) = $0 { p.subtitle.hasPrefix("2 of 2") } else { false } })
}

// What waits (Wi-Fi, a connection, room) keeps the keeper and the Mac's activity, but the Dock bar, the Quit
// question and the system item's "Downloading" follow only what moves (review r2 m-r2-2).
@Test func waitingDownloadsNeverReadAsInProgress() {
    var mac = KeeperLogic(platform: .mac)
    let waiting = KeeperFacts(left: 1, bytesDone: 0, bytesTotal: 100, title: "Severance", done: [], running: 0)
    let effects = mac.on(.facts(waiting))
    #expect(effects.contains(.beginActivity))
    #expect(!effects.contains { if case .dock = $0 { true } else { false } })
    #expect(!KeeperLogic.asksBeforeQuit(waiting))
    // It starts moving: the bar and the question come.
    let moving = KeeperFacts(left: 1, bytesDone: 10, bytesTotal: 100, title: "Severance", done: [], running: 1)
    #expect(mac.on(.facts(moving)).contains(.dock(0.1)))
    #expect(KeeperLogic.asksBeforeQuit(moving))
    // Back to waiting: the bar goes, the activity stays.
    let back = mac.on(.facts(waiting))
    #expect(back.contains(.dock(nil)) && !back.contains(.endActivity))
    // iOS 26: the system item never says Downloading while nothing moves.
    var phone = KeeperLogic(platform: .continued)
    _ = phone.on(.facts(waiting))
    _ = phone.on(.userAction)
    let held = phone.on(.facts(waiting)).compactMap { if case .progress(let p) = $0 { p } else { nil } }.first
    #expect(held?.title == "Waiting")
    let going = phone.on(.facts(moving)).compactMap { if case .progress(let p) = $0 { p } else { nil } }.first
    #expect(going?.title == "Downloading Severance")
}

// The done set is read again only when the titles or their done count changed (review r2 m-r2-4).
@Test func theDoneSetIsReadOnlyWhenItCanHaveChanged() throws {
    let json = #"""
    {"storage": {"downloadsBytes": 0, "freeBytes": null, "neededBytes": null}, "settings": {"wifiOnly": true, "smart": true, "prepare": true},
     "active": {"running": 1, "queued": 0, "waiting": 0, "mobileData": false, "bytesDone": 0, "bytesTotal": 0, "title": null},
     "downloading": [], "locked": false,
     "titles": [{"itemId": "tt1", "kind": "movie", "name": "Sintel", "poster": null, "count": 1, "bytes": 1, "rows": [
       {"id": "d1", "kind": "movie", "itemId": "tt1", "videoId": "tt1", "season": null, "episode": null, "name": "Sintel",
        "episodeTitle": null, "poster": null, "still": null, "runtime": null, "released": null, "state": "done", "reason": null,
        "mobileData": false, "bytesDone": 1, "bytesTotal": 1, "speedBps": null, "etaSecs": null, "quality": null, "subtitles": []}]}]}
    """#
    let snapshot = try JSONDecoder().decode(DownloadsSnapshot.self, from: Data(json.utf8))
    #expect(KeeperFacts.of(snapshot).done == ["d1"])
    let key = KeeperFacts.titlesKey(snapshot)
    let same = KeeperFacts(left: 1, bytesDone: 0, bytesTotal: 0, title: nil, done: ["kept"], titles: key)
    #expect(KeeperFacts.of(snapshot, previous: same).done == ["kept"])
    let fewer = KeeperFacts(left: 1, bytesDone: 0, bytesTotal: 0, title: nil, done: ["kept"], titles: 0)
    #expect(KeeperFacts.of(snapshot, previous: fewer).done == ["d1"])
    // Another title in its place, the same count (another profile's list): read again (review r3 N7).
    let other = try JSONDecoder().decode(DownloadsSnapshot.self, from: Data(json.replacingOccurrences(of: "tt1", with: "tt2").utf8))
    #expect(KeeperFacts.titlesKey(other) != key)
    #expect(KeeperFacts.of(other, previous: KeeperFacts.of(snapshot)).titles == KeeperFacts.titlesKey(other))
    var stale = KeeperFacts.of(snapshot)
    stale.done = ["kept"]
    #expect(KeeperFacts.of(other, previous: stale).done == ["d1"])
}

// The task waits for every tap's answer, however slow the add is; once all are answered and the core counted
// nothing, it goes. `settle` stays the bound for a core that never answers (review r3 N2).
@Test func aTapWaitsForItsAnswer() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 0)))
    _ = keeper.on(.userAction)
    _ = keeper.on(.userAction)
    #expect(!keeper.on(.facts(facts(left: 0))).contains(.end(success: true)))
    // One of two answered: the other add may still be reading its meta.
    #expect(!keeper.on(.answered).contains(.end(success: true)))
    #expect(keeper.task)
    #expect(keeper.on(.answered).contains(.end(success: true)))
    // An answered tap whose download runs keeps the task.
    _ = keeper.on(.userAction)
    _ = keeper.on(.facts(facts(left: 1)))
    #expect(!keeper.on(.answered).contains(.end(success: true)))
    #expect(keeper.task)
    let source = try? String(contentsOf: URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Downloads/DownloadKeeper.swift"), encoding: .utf8)
    #expect(DownloadKeeper.settleLimit >= .seconds(30))
    #expect(source?.contains("self?.handle(.answered)") == true)
}

// A queue that empties while a tap waits for its answer keeps the task until the answer (review r4 N11).
@Test func aTapWaitingForItsAnswerOutlivesTheQueue() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 0)))
    _ = keeper.on(.userAction)
    _ = keeper.on(.facts(facts(left: 1)))
    _ = keeper.on(.answered)
    _ = keeper.on(.userAction)
    _ = keeper.on(.facts(facts(left: 1)))
    #expect(!keeper.on(.facts(facts(left: 0))).contains(.end(success: true)))
    #expect(keeper.task)
    #expect(keeper.on(.answered).contains(.end(success: true)))
}

// A refused or expired task forgets its taps: the next tap counts from none (review r3 N8).
@Test func anExpiryForgetsItsTaps() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 0)))
    _ = keeper.on(.userAction)
    _ = keeper.on(.expired)
    let next = keeper.on(.userAction).compactMap { if case .submit(let p) = $0 { p } else { nil } }.first
    #expect(next?.subtitle.hasPrefix("1 of 2") == false)
    #expect(next?.total == 100)
}

// Library's count is this profile's moving rows, not the device's `active` (review r3 N4).
@Test func libraryCountsTheProfilesOwnDownloads() throws {
    let row = { (id: String, state: String) in
        #"{"id": "\#(id)", "kind": "movie", "itemId": "tt1", "videoId": "tt1", "season": null, "episode": null, "name": "Sintel", "episodeTitle": null, "poster": null, "still": null, "runtime": null, "released": null, "state": "\#(state)", "reason": null, "mobileData": false, "bytesDone": 0, "bytesTotal": 1, "speedBps": null, "etaSecs": null, "quality": null, "subtitles": []}"#
    }
    let json = { (rows: [String]) in
        #"""
        {"storage": {"downloadsBytes": 0, "freeBytes": null, "neededBytes": null}, "settings": {"wifiOnly": true, "smart": true, "prepare": true},
         "active": {"running": 3, "queued": 2, "waiting": 0, "mobileData": false, "bytesDone": 0, "bytesTotal": 0, "title": null},
         "downloading": [\#(rows.joined(separator: ","))], "titles": []}
        """#
    }
    let kid = try JSONDecoder().decode(DownloadsSnapshot.self, from: Data(json([]).utf8))
    #expect(kid.moving == 0)
    let mine = try JSONDecoder().decode(DownloadsSnapshot.self, from: Data(json([row("a", "running"), row("b", "queued"), row("c", "paused"), row("d", "waiting")]).utf8))
    #expect(mine.moving == 2)
}

// The season and series confirms hold the item they ask about, so Delete acts on it whatever SwiftUI does to the
// binding first (review r3 N6).
@Test func deleteConfirmsHoldTheirItem() throws {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let downloads = try String(contentsOf: app.appending(path: "Downloads/DownloadsScreen.swift"), encoding: .utf8)
    let title = try String(contentsOf: app.appending(path: "Title/TitleScreen.swift"), encoding: .utf8)
    let confirm = try String(contentsOf: app.appending(path: "Downloads/DownloadControlView.swift"), encoding: .utf8)
    #expect(downloads.contains(".downloadConfirm(item: $deleting,"))
    #expect(title.contains(".downloadConfirm(item: $deletingSeason,"))
    #expect(confirm.contains("titleVisibility: .visible, presenting: item"))
    #expect(confirm.contains("Button(\"Delete\") { delete(value) }"))
}

// A download waiting for Wi-Fi, a connection, room or the app is still left to do: the keeper holds on for it,
// and a locked session's `active` (no rows) counts the same (the core's 0ba7e2f63).
@Test func waitingDownloadsAreLeftToDo() throws {
    let json = #"""
    {"storage": {"downloadsBytes": 0, "freeBytes": null, "neededBytes": null}, "settings": {"wifiOnly": true, "smart": true, "prepare": true},
     "active": {"running": 1, "queued": 2, "waiting": 3, "mobileData": true, "bytesDone": 5, "bytesTotal": 10, "title": null},
     "downloading": [], "titles": []}
    """#
    let snapshot = try JSONDecoder().decode(DownloadsSnapshot.self, from: Data(json.utf8))
    #expect(snapshot.active.waiting == 3 && snapshot.active.mobileData == true)
    #expect(KeeperFacts.of(snapshot).left == 6)
    #expect(KeeperLogic.asksBeforeQuit(KeeperFacts.of(snapshot)))
}

// A core opened again knows neither the platform's hold nor the network: the next event says the hold again
// (review r1 M1).
@Test func aViewOpenedAgainHearsDownloadsAllowedAgain() {
    var keeper = KeeperLogic(platform: .foreground)
    _ = keeper.on(.facts(facts(left: 1)))
    _ = keeper.on(.background)
    // Nothing changed: nothing to say.
    #expect(keeper.on(.facts(facts(left: 1))) == [])
    keeper.resend()
    #expect(keeper.on(.facts(facts(left: 1))) == [.allowed(false, reason: "app")])
}

@Test func aCoreOpenedAgainHearsTheNetworkAndTheHold() throws {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let events = try String(contentsOf: app.appending(path: "App/SystemEvents.swift"), encoding: .utf8)
    let shell = try String(contentsOf: app.appending(path: "App/MarqueeApp.swift"), encoding: .utf8)
    let keeper = try String(contentsOf: app.appending(path: "Downloads/DownloadKeeper.swift"), encoding: .utf8)
    #expect(events.contains("if let last { core.lifecycle(\"networkChanged\", last.fields) }"))
    #expect(shell.contains(".task(id: core.generation) { system.resend() }"))
    #expect(keeper.contains("logic.resend()"))
}

// Only iOS sends its free space; the Mac's purgeable space would admit what the disk cannot hold (review r1 M3).
@MainActor @Test func onlyIOSSendsFreeBytes() throws {
    #expect(!KeeperLogic.reportsFreeBytes(.mac))
    #expect(KeeperLogic.reportsFreeBytes(.continued))
    #expect(KeeperLogic.reportsFreeBytes(.foreground))
    // This build is a Mac: its keeper never puts the field in.
    #expect(!KeeperLogic.reportsFreeBytes(DownloadKeeper.platform))
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let keeper = try String(contentsOf: app.appending(path: "Downloads/DownloadKeeper.swift"), encoding: .utf8)
    #expect(keeper.components(separatedBy: "fields[\"freeBytes\"]").count - 1 == 1)
    #expect(keeper.contains("if KeeperLogic.reportsFreeBytes(Self.platform), let free = freeBytes() { fields[\"freeBytes\"] = free }"))
}

// One continued-task identifier for the process, under the wildcard Info.plist permits, registered once (review r1 m5).
@Test func theContinuedTaskHasOneIdentifierRegisteredOnce() throws {
    let id = KeeperLogic.taskIdentifier(bundle: "app.marquee.dev")
    #expect(id == KeeperLogic.taskIdentifier(bundle: "app.marquee.dev"))
    #expect(id == "app.marquee.dev.downloads.queue")
    let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "..")
    let spec = try String(contentsOf: root.appending(path: "project.yml"), encoding: .utf8)
    #expect(spec.contains(#"BGTaskSchedulerPermittedIdentifiers: ["$(PRODUCT_BUNDLE_IDENTIFIER).downloads.*"]"#))
    let keeper = try String(contentsOf: root.appending(path: "Marquee/Downloads/DownloadKeeper.swift"), encoding: .utf8)
    #expect(keeper.contains("if !handlerRegistered {\n            handlerRegistered = BGTaskScheduler.shared.register(forTaskWithIdentifier: id"))
    #expect(!keeper.contains("UUID()"))
}

@Test func theKeeperOnlyPerformsTheReducersEffects() throws {
    // Read from the sources: the iOS keeper submits, ends and sends only what `KeeperLogic` decides.
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let text = try String(contentsOf: app.appending(path: "Downloads/DownloadKeeper.swift"), encoding: .utf8)
    let count = { (needle: String) in text.components(separatedBy: needle).count - 1 }
    #expect(count("BGTaskScheduler.shared.submit(") == 1)
    #expect(count("submit(progress)") == 1)
    #expect(count("case .submit(let progress): submit(progress)") == 1)
    #expect(count("for effect in logic.on(event) { perform(effect) }") == 1)
    #expect(count("ProcessInfo.processInfo.beginActivity(") == 1)
    #expect(count("case .beginActivity:") == 1)
}

// The keeper follows `downloads` for the core's life: a locked session (a cold start on a PIN profile, the picker)
// subscribes too and hears the device's `active` (review r1 M2, the core's 0ba7e2f63).
@MainActor @Test func theKeeperFollowsDownloadsWhileLocked() async throws {
    let core = RealCore()
    #expect(await core.ready())
    try await core.client.perform("setPin", ["profile": "default", "pin": "4829"])
    try await core.client.perform("lockSession")
    // A profile's view is refused while locked; the keeper's is not.
    let library = LiveRecord<LibrarySnapshot>("library", core: core.client)
    library.start()
    #expect(await eventually { library.failure != nil })
    let keeper = DownloadKeeper(core: core.client)
    keeper.begin()
    #expect(await eventually { keeper.snapshot != nil })
    #expect(keeper.view?.failure == nil)
    #expect(keeper.snapshot?.downloading.isEmpty == true && keeper.snapshot?.active.title == nil)
    #expect(keeper.snapshot?.locked == true)
    // The app opens it once per core, with no profile gate (review r2 C1).
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let shell = try String(contentsOf: app.appending(path: "App/MarqueeApp.swift"), encoding: .utf8)
    #expect(shell.contains(".task(id: downloadsKey) { downloads.begin() }"))
    #expect(shell.contains("private var downloadsKey: Int { core.generation }"))
}

// A profile switch goes with the keeper's view open; the same subscription follows the new session and hears its
// snapshot, through a lock and an unlock too (review r2 C1).
@MainActor @Test func aSwitchGoesWithTheKeepersViewOpen() async throws {
    let core = RealCore()
    #expect(await core.ready())
    let made = try await core.client.call("createProfile", ["name": "Ada", "avatar": ""], as: ProfilesSnapshot.self)
    let other = try #require(made.profiles.first { $0.id != made.active }?.id)
    let keeper = DownloadKeeper(core: core.client)
    keeper.begin()
    #expect(await eventually { keeper.snapshot != nil })
    let sub = keeper.view?.sub
    let landed = keeper.view?.landed ?? 0
    let switched = try await core.client.call("switchProfile", ["profile": other], as: ProfilesSnapshot.self)
    #expect(switched.active == other)
    // The same view, told of the new session.
    #expect(await eventually { (keeper.view?.landed ?? 0) > landed })
    #expect(keeper.view?.sub == sub)
    #expect(keeper.snapshot != nil && keeper.view?.failure == nil)
    #expect(keeper.snapshot?.locked != true)
    // Back to the owner, and a lock and an unlock, with the view still open.
    _ = try await core.client.call("switchProfile", ["profile": made.active], as: ProfilesSnapshot.self)
    try await core.client.perform("setPin", ["profile": made.active, "pin": "4829"])
    try await core.client.perform("lockSession")
    #expect(await eventually { keeper.snapshot?.locked == true })
    try await core.client.perform("unlockProfile", ["pin": "4829"])
    #expect(await eventually { keeper.snapshot?.locked == false })
    #expect(keeper.view?.sub == sub && keeper.view?.failure == nil)
}

// Logout, restart and shutdown hold the downloads without asking; a user's Quit asks (review r1 m4).
@Test func aSystemQuitDoesNotAsk() {
    for reason in [kAELogOut, kAEReallyLogOut, kAEShowRestartDialog, kAERestart, kAEShowShutdownDialog, kAEShutDown] {
        #expect(!MacAppDelegate.asks(quitReason: OSType(reason)), "\(reason)")
    }
    #expect(MacAppDelegate.asks(quitReason: nil))
    #expect(MacAppDelegate.asks(quitReason: OSType(kAEQuitApplication)))
}

// A download keeps App Nap off, not the Mac awake (review r1 m3).
@MainActor @Test func theMacActivityLetsTheMacSleep() {
    #expect(DownloadKeeper.activityOptions == .userInitiatedAllowingIdleSystemSleep)
    #expect(!DownloadKeeper.activityOptions.contains(.idleSystemSleepDisabled))
}

// Quit waits for the core's answer to the hold (or 2 s) before the app goes (review r1 M4).
@MainActor @Test func quitWaitsForTheCoresAnswer() async throws {
    let core = RealCore()
    #expect(await core.ready())
    let keeper = DownloadKeeper(core: core.client)
    var answered = 0
    keeper.holdForQuit { answered += 1 }
    // Not before the core has answered.
    #expect(answered == 0)
    #expect(await eventually { answered == 1 })
    // Once, though the time limit comes after the answer.
    try await Task.sleep(for: .milliseconds(2300))
    #expect(answered == 1)
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let text = try String(contentsOf: app.appending(path: "Downloads/DownloadKeeper.swift"), encoding: .utf8)
    #expect(text.contains("keeper.holdForQuit { sender.reply(toApplicationShouldTerminate: true) }\n            return .terminateLater"))
}

// MARK: The network (plans/offline-downloads.md 4.13)

@Test func thePathMapsToNoneMeteredAndLowData() {
    func report(_ satisfied: Bool, wifi: Bool = false, cellular: Bool = false, expensive: Bool = false, constrained: Bool = false, desktop: Bool = false) -> NetworkReport {
        NetworkReport.of(satisfied: satisfied, wifi: wifi, ethernet: false, cellular: cellular, expensive: expensive, constrained: constrained, desktop: desktop)
    }
    #expect(report(false, wifi: true, expensive: true) == NetworkReport(network: "none", metered: false, lowData: false))
    #expect(report(true, wifi: true) == NetworkReport(network: "wifi", metered: false, lowData: false))
    // A phone's hotspot: Wi-Fi, but the cost flag says metered.
    #expect(report(true, wifi: true, expensive: true) == NetworkReport(network: "wifi", metered: true, lowData: false))
    #expect(report(true, cellular: true, expensive: true, constrained: true) == NetworkReport(network: "cellular", metered: true, lowData: true))
    // A Mac never holds downloads for cost (its switch is hidden).
    #expect(report(true, wifi: true, expensive: true, constrained: true, desktop: true) == NetworkReport(network: "wifi", metered: false, lowData: false))
    let fields = report(true, wifi: true, expensive: true).fields
    #expect(fields["network"] as? String == "wifi" && fields["metered"] as? Bool == true && fields["lowData"] as? Bool == false)
}

// MARK: A real core

@MainActor @Test func theDownloadsViewDecodesAndItsOpsAnswer() async throws {
    let core = RealCore()
    #expect(await core.ready())
    let downloads = LiveRecord<DownloadsSnapshot>("downloads", core: core.client)
    downloads.start()
    #expect(await eventually { downloads.snapshot != nil })
    #expect(downloads.failure == nil)
    #expect(downloads.snapshot?.settings == DownloadSettings(wifiOnly: true, smart: true, prepare: true))
    #expect(downloads.snapshot?.downloading.isEmpty == true && downloads.snapshot?.titles.isEmpty == true)
    downloads.performNow("setDownloadSettings", ["smart": false])
    #expect(await eventually { downloads.snapshot?.settings.smart == false })
    try await core.client.perform("downloadsAllowed", ["allowed": false, "reason": "app", "freeBytes": Int64(10) << 30])
    core.client.lifecycle("networkChanged", NetworkReport(network: "none", metered: false, lowData: false).fields)
    try await core.client.perform("downloadsAllowed", ["allowed": true])
    #expect(downloads.failure == nil)
}

// A refused op says so, in the shared words, until the next op or Dismiss; a later success of another op does not
// clear it behind the user's back (review r3 N1).
@MainActor @Test func aRefusedDownloadSaysSo() async throws {
    let core = RealCore()
    #expect(await core.ready())
    let keeper = DownloadKeeper(core: core.client)
    keeper.begin()
    #expect(await eventually { keeper.snapshot != nil })
    // No addon answers this title: the core refuses the add.
    keeper.add(kind: "movie", itemId: "tt0000001", scope: "video", videoId: "tt0000001")
    #expect(await eventually(10) { keeper.failure != nil })
    #expect(keeper.failure == DownloadCopy.addFailed)
    keeper.dismissFailure()
    #expect(keeper.failure == nil)
    keeper.add(kind: "movie", itemId: "tt0000001", scope: "video", videoId: "tt0000001")
    #expect(await eventually(10) { keeper.failure != nil })
    // The next op starts clean.
    keeper.setSettings(smart: false)
    #expect(keeper.failure == nil)
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    for file in ["Downloads/DownloadsScreen.swift", "Title/TitleScreen.swift", "Settings/DownloadsSettings.swift"] {
        let text = try String(contentsOf: app.appending(path: file), encoding: .utf8)
        #expect(text.contains(".downloadProblem(keeper)"), "\(file)")
    }
}

// Every window runs `begin()`; one view serves them all, and a core opened again gets a new one (review r3 N3).
@MainActor @Test func aSecondWindowKeepsTheOneView() async throws {
    let core = RealCore()
    #expect(await core.ready())
    let keeper = DownloadKeeper(core: core.client)
    keeper.begin()
    let first = try #require(keeper.view)
    keeper.begin()
    #expect(keeper.view === first)
    #expect(await eventually { keeper.snapshot != nil })
}

// MARK: The offline banner in the shell (plans/offline-downloads.md 3.5, review r4)

private func offlineSnapshot(_ states: [String]) throws -> DownloadsSnapshot {
    let rows = states.enumerated().map { i, state in
        #"{"id": "r\#(i)", "kind": "movie", "itemId": "tt1", "videoId": "tt1", "season": null, "episode": null, "name": "Sintel", "episodeTitle": null, "poster": null, "still": null, "runtime": null, "released": null, "state": "\#(state)", "reason": null, "mobileData": false, "bytesDone": 1, "bytesTotal": 1, "speedBps": null, "etaSecs": null, "quality": null, "subtitles": []}"#
    }
    let titles = rows.isEmpty ? "" : #"{"itemId": "tt1", "kind": "movie", "name": "Sintel", "poster": null, "count": \#(rows.count), "bytes": 1, "rows": [\#(rows.joined(separator: ","))]}"#
    let json = #"""
    {"storage": {"downloadsBytes": 0, "freeBytes": null, "neededBytes": null}, "settings": {"wifiOnly": true, "smart": true, "prepare": true},
     "active": {"running": 0, "queued": 0, "waiting": 0, "mobileData": false, "bytesDone": 0, "bytesTotal": 0, "title": null},
     "downloading": [], "titles": [\#(titles)], "profile": "default"}
    """#
    return try JSONDecoder().decode(DownloadsSnapshot.self, from: Data(json.utf8))
}

// Offline on every screen but TV and the player; Go to Downloads only with a done download of this profile and
// away from the Downloads pages.
@Test func theOfflineBannerSaysWhatStillPlays() throws {
    #expect(OfflineBannerRule.shows(offline: true, tv: false, immersed: false))
    #expect(!OfflineBannerRule.shows(offline: false, tv: false, immersed: false))
    #expect(!OfflineBannerRule.shows(offline: true, tv: true, immersed: false))
    #expect(!OfflineBannerRule.shows(offline: true, tv: false, immersed: true))
    let done = try offlineSnapshot(["done"])
    #expect(done.profile == "default")
    #expect(OfflineBannerRule.offersDownloads(done, onDownloads: false))
    #expect(!OfflineBannerRule.offersDownloads(done, onDownloads: true))
    #expect(!OfflineBannerRule.offersDownloads(try offlineSnapshot(["failed", "missing"]), onDownloads: false))
    #expect(!OfflineBannerRule.offersDownloads(try offlineSnapshot([]), onDownloads: false))
    #expect(!OfflineBannerRule.offersDownloads(nil, onDownloads: false))
    #expect(OfflineBannerRule.words(offersDownloads: true) == "You're offline. Your downloads still play.")
    #expect(OfflineBannerRule.words(offersDownloads: false) == "You're offline.")
}

// The banner belongs to the shell: it takes its own height over any page (here a plain one, not Home), and the
// shell puts it over every place on iPhone, iPad and the Mac; Home draws none of its own.
@MainActor @Test func theShellShowsTheOfflineBannerOverAnyPage() throws {
    let page = { (shown: Bool) in
        NSHostingView(rootView: Text("Search").frame(width: 390, height: 200)
            .modifier(OfflineShell(shown: shown, gutter: 20, open: nil)).fixedSize()).fittingSize.height
    }
    #expect(page(true) > page(false))
    // Stacked (iPhone and iPad), the page starts at the banner's foot: a navigation stack's bar starts under it.
    let stacked = { (shown: Bool) in
        NSHostingView(rootView: Text("Search").frame(width: 390, height: 200)
            .modifier(OfflineShell(shown: shown, gutter: 20, open: nil, stacked: true)).fixedSize()).fittingSize.height
    }
    #expect(stacked(true) == page(true))
    #expect(stacked(false) == page(false))
    #expect(!OfflineShell.stackedHere, "the Mac keeps its inset")
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let control = try String(contentsOf: app.appending(path: "Downloads/DownloadControlView.swift"), encoding: .utf8)
    #expect(control.contains("#if os(iOS)\n    static let stackedHere = true"), "iPhone and iPad stack the banner over the places")
    let shell = try String(contentsOf: app.appending(path: "App/RootView.swift"), encoding: .utf8)
    #expect(shell.components(separatedBy: "places\n        .modifier(offline)").count == 2, "iOS")
    #expect(shell.contains("places\n            .modifier(offline)"), "macOS")
    let home = try String(contentsOf: app.appending(path: "Home/HomeScreen.swift"), encoding: .utf8)
    #expect(!home.contains("OfflineBanner"))
}

// Going offline is said once, politely, and only the constant: from the one place that sees the change, never
// from a window's banner, so a rebuilt shell or a second window says nothing again (review r5 M2).
@MainActor @Test func goingOfflineIsSaidOncePolitely() throws {
    let said = try #require(OfflineBannerRule.announcement(was: false, now: true))
    #expect(String(said.characters) == "You're offline.")
    #expect(said.accessibilitySpeechAnnouncementPriority == .low)
    #expect(OfflineBannerRule.announcement(was: true, now: true) == nil)
    #expect(OfflineBannerRule.announcement(was: false, now: false) == nil)
    #expect(OfflineBannerRule.announcement(was: true, now: false) == nil)
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let control = try String(contentsOf: app.appending(path: "Downloads/DownloadControlView.swift"), encoding: .utf8)
    #expect(!control.contains("Announcement"), "the banner says nothing itself")
}

// Downloads pages on screen are a set: a page that appears twice and goes once leaves none behind, so Go to
// Downloads never stays off (review r5 M3).
@MainActor @Test func downloadsPagesNeverDrift() {
    let keeper = DownloadKeeper(core: RealCore().client)
    let (one, two) = (UUID(), UUID())
    keeper.downloadsPage(one, shown: true)
    keeper.downloadsPage(one, shown: true)
    keeper.downloadsPage(two, shown: true)
    keeper.downloadsPage(one, shown: false)
    #expect(keeper.downloadsPages == [two])
    keeper.downloadsPage(two, shown: false)
    keeper.downloadsPage(two, shown: false)
    #expect(keeper.downloadsPages.isEmpty)
}

// A failed op is said once, by the keeper, not by every page that shows the line (review r4 N12); another
// profile's snapshot clears the line (r4 N13).
@MainActor @Test func aFailureIsSaidOnceAndStaysWithItsProfile() async throws {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    let screens = try String(contentsOf: app.appending(path: "Downloads/DownloadsScreen.swift"), encoding: .utf8)
    let keeperText = try String(contentsOf: app.appending(path: "Downloads/DownloadKeeper.swift"), encoding: .utf8)
    #expect(!screens.contains("Announcement("))
    #expect(keeperText.contains("AccessibilityNotification.Announcement(words).post()"))
    let core = RealCore()
    #expect(await core.ready())
    let keeper = DownloadKeeper(core: core.client)
    keeper.begin()
    #expect(await eventually { keeper.snapshot?.profile != nil })
    keeper.add(kind: "movie", itemId: "tt0000001", scope: "video", videoId: "tt0000001")
    #expect(await eventually(10) { keeper.failure != nil })
    keeper.noteProfile(keeper.snapshot?.profile)
    #expect(keeper.failure != nil, "the same profile keeps it")
    keeper.noteProfile("another")
    #expect(keeper.failure == nil)
}

// A batch that ends leaves the system's item whole and saying so, never its last "7 of 7 · 99%" (the iphone-a walk,
// 2026-10-28): the finished progress goes before the task ends.
@Test func aFinishedBatchLeavesTheItemWhole() {
    var keeper = KeeperLogic(platform: .continued)
    _ = keeper.on(.facts(facts(left: 0)))
    _ = keeper.on(.userAction)
    var moving = facts(left: 1, done: ["a"], bytes: (99, 100))
    moving.running = 1
    _ = keeper.on(.facts(moving))
    _ = keeper.on(.answered)
    let last = keeper.on(.facts(facts(left: 0, done: ["a", "b"], title: nil)))
    let shown = last.compactMap { if case .progress(let p) = $0 { p } else { nil } }.last
    #expect(shown?.title == DownloadCopy.finished)
    #expect(shown?.subtitle == "2 of 2")
    #expect(shown.map { $0.completed == $0.total } == true)
    let order = last.map { if case .progress = $0 { "progress" } else if case .end = $0 { "end" } else { "" } }.filter { !$0.isEmpty }
    #expect(order == ["progress", "end"])
}
