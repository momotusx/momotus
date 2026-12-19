import AppKit
import SwiftUI
import Testing
@testable import Marquee

// The subtitle menu, the versions panel, Settings' Subtitle look and two cues, drawn by the app's own views over the
// bundled still into PNGs (plans/2026-12-18-subtitle-menu-versions-panel.md), for a look in CI where no device runs.
// Hosted by the Mac app, so its fonts, words and still are there; the data is the rule tests' (Tests/PanelFixtures.swift)
// on a core in a temporary folder, and nothing loads from the network. The Mac's views at each size: tvOS and the
// iPhone build their own branches, which a Mac cannot draw. Runs only with MARQUEE_SHOTS_DIR set (CI's apple-test).

@MainActor @Test func drawTheSubtitleMenuThePanelAndTheLooks() async throws {
    guard let dir = ProcessInfo.processInfo.environment["MARQUEE_SHOTS_DIR"] else { return }
    let temp = FileManager.default.temporaryDirectory.appending(path: "mq-shots-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: temp, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: temp) }
    // The player and the versions read these through their debug fixtures, before anything else asks.
    let versionsFile = temp.appending(path: "versions.json")
    let playbackFile = temp.appending(path: "playback.json")
    // The pick, the row the panel lands on (the TV's focus), carries a sound badge and On this device: every mark a
    // focused row draws, to see they stay readable on its fill.
    let pick = PanelFixtures.row("a", "1080p", seeds: 1204, gb: 4)
    let marked = pick.replacingOccurrences(of: #""features": []"#, with: #""features": ["5.1"], "onDevice": "On this device""#)
    let versionsJSON = PanelFixtures.versions(hidden: PanelFixtures.fourKHidden).replacingOccurrences(of: pick, with: marked)
    #expect(versionsJSON.components(separatedBy: "On this device").count == 3)
    try Data(versionsJSON.utf8).write(to: versionsFile)
    try Data(PanelFixtures.playback().utf8).write(to: playbackFile)
    UserDefaults.standard.set(versionsFile.path, forKey: "MQVersionsFixture")
    UserDefaults.standard.set(playbackFile.path, forKey: "MQPlaybackFixture")
    // The host app's own defaults: a later run of the app must not read a deleted temporary file.
    defer { for key in ["MQVersionsFixture", "MQPlaybackFixture"] { UserDefaults.standard.removeObject(forKey: key) } }
    #expect(DebugHooks.versionsFixture != nil && DebugHooks.playbackFixture != nil)

    let core = CoreClient(directory: temp.appending(path: "core", directoryHint: .isDirectory))
    let target = PlayTargetInfo(kind: "movie", itemId: "tt2285752", videoId: "tt2285752", title: "Tears of Steel", poster: nil, resumeMs: nil)
    let versions = VersionsModel(target: target, core: core)
    let player = PlayerModel(route: PlayRoute(versionsSub: 0, key: "a", target: target, tapped: .now), versions: versions, core: core)
    await player.run()
    // The first English file on: the menu opens on it, its files and their badges listed.
    player.chooseSubtitle(player.playback?.subtitles.first)
    #expect(player.playback?.subtitles.count == 5)

    let still = Bundle.main.url(forResource: "subtitle-look-still", withExtension: "jpg").flatMap { NSImage(contentsOf: $0) }
    #expect(still != nil)
    let shots = Shots(dir: dir, still: still)

    for (name, size, upright) in [("tv", CGSize(width: 1920, height: 1080), false), ("phone-across", CGSize(width: 844, height: 390), false),
                                  ("phone-upright", CGSize(width: 390, height: 844), true)] {
        // The bar's room as PlayerControls leaves it, and the window's width less its margins.
        let menu = SubtitleMenuPanel(model: player, upright: upright, maxHeight: max(240, min(560, size.height - 150)),
                                     maxWidth: size.width - 2 * Theme.Space.m, allOptions: { _ in }, close: {})
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color(white: 0.16)))
        try await shots.take("menu-\(name)", size) {
            menu.padding(.trailing, size.width > size.height ? size.width * 0.06 : 0).padding(.bottom, 96)
        }
    }
    // The panel in each form's own sizes: the TV's share, a phone held across, an upright phone's sheet.
    for (name, size, form) in [("tv", CGSize(width: 1920, height: 1080), VersionsPanelRules.Form.tv),
                               ("phone-across", CGSize(width: 844, height: 390), .phone), ("phone-upright", CGSize(width: 390, height: 844), .phone)] {
        try await shots.take("panel-\(name)", size, alignment: .center) {
            VersionsPanel(model: versions, heading: target.title, playingKey: "a", cap: 10 * 1_073_741_824, choose: { _ in }, close: {},
                          form: form)
        }
    }
    try await shots.take("looks", CGSize(width: 760, height: 900), picture: false, alignment: .top) {
        SubtitleLookChooser(selected: .standard) { _ in }.padding(24)
    }
    for look in [SubtitleLook.standard, .classic] {
        try await shots.take("cue-\(look.rawValue)", CGSize(width: 1920, height: 1080), alignment: .bottom) {
            SubtitleBlock(first: StreamChoice.words.looks.sample, second: nil, size: .medium, look: look, insists: false,
                          pictureHeight: 1080, phone: false)
                .padding(.bottom, 1080 * 0.08)
        }
    }
}

/// Draws a view in a window of its own, off the screen, as the app lays it out (scroll views and fields included,
/// which `ImageRenderer` leaves blank), and writes `apple-<name>.png`.
@MainActor private struct Shots {
    let dir: String
    let still: NSImage?

    func take<V: View>(_ name: String, _ size: CGSize, picture: Bool = true, alignment: Alignment = .bottomTrailing,
                       @ViewBuilder _ content: () -> V) async throws {
        let root = ZStack(alignment: alignment) {
            Theme.Palette.bg
            if picture, let still {
                Image(nsImage: still).resizable().scaledToFill().frame(width: size.width, height: size.height).clipped()
            }
            content()
        }
        .frame(width: size.width, height: size.height)
        .environment(\.colorScheme, .dark)
        let host = NSHostingView(rootView: root)
        host.frame = CGRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: host.frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host
        window.setFrameOrigin(NSPoint(x: -30000, y: -30000))
        window.orderFrontRegardless()
        defer { window.orderOut(nil) }
        // onAppear, the focus and the first layout pass.
        try await Task.sleep(for: .seconds(1))
        host.layoutSubtreeIfNeeded()
        let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let png = try #require(rep.representation(using: .png, properties: [:]))
        try png.write(to: URL(filePath: "\(dir)/apple-\(name).png"))
    }
}
