import CoreGraphics
import Foundation
import SwiftUI
import Testing

// The loading layer (design/DECISION.md "Loading", plans/loading-deck-build.md 6a): the logo trimmed and filled from
// the left by the start progress, the name when there is no logo, the art hidden in a zap until What is this?, and
// the layer over a start only (a stall keeps the spinner).

private func source(_ path: String) throws -> String {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee")
    return try String(contentsOf: app.appending(path: path), encoding: .utf8)
}

@Test func theSolidCopyIsRevealedFromTheLeftWithAFeatheredEdge() {
    let none = LoadingRules.revealEdge(0)
    #expect(abs(none.from + 0.06) < 1e-9 && abs(none.to) < 1e-9, "at 0 nothing of the solid copy shows")
    let half = LoadingRules.revealEdge(0.5)
    #expect(abs(half.from - 0.47) < 1e-9 && abs(half.to - 0.53) < 1e-9)
    let all = LoadingRules.revealEdge(1)
    #expect(abs(all.from - 1) < 1e-9, "at 1 the whole mark is solid")
    #expect(abs(LoadingRules.revealEdge(1.4).from - 1) < 1e-9 && abs(LoadingRules.revealEdge(-1).from + 0.06) < 1e-9)
    #expect(LoadingRules.feather == 0.06 && LoadingRules.faint == 0.2 && LoadingRules.backdropOpacity == 0.3)
}

@Test func theFillNeverRunsBackAndIsFullOnceTheCoreIsReady() {
    #expect(LoadingRules.fill(after: 0, progress: nil, ready: false) == 0)
    #expect(LoadingRules.fill(after: 0, progress: 0.4, ready: false) == 0.4)
    #expect(LoadingRules.fill(after: 0.4, progress: 0.2, ready: false) == 0.4, "a lower value never empties the mark")
    #expect(LoadingRules.fill(after: 0.4, progress: nil, ready: false) == 0.4)
    #expect(LoadingRules.fill(after: 0.7, progress: nil, ready: true) == 1, "ready has no start progress: the mark is full")
    #expect(LoadingRules.fill(after: 0, progress: 3, ready: false) == 1)
}

@Test func theMarkWaitsForTheLogoAndFallsBackToTheName() {
    #expect(LoadingRules.mark(known: false, logo: nil, loaded: false, done: false) == .waiting, "no name before the details say there is no logo")
    #expect(LoadingRules.mark(known: true, logo: "https://x/logo.png", loaded: false, done: false) == .waiting)
    #expect(LoadingRules.mark(known: true, logo: "https://x/logo.png", loaded: true, done: true) == .logo)
    #expect(LoadingRules.mark(known: true, logo: "https://x/logo.png", loaded: false, done: true) == .name, "a logo that did not load")
    #expect(LoadingRules.mark(known: true, logo: nil, loaded: false, done: true) == .name)
}

/// A title the meta addon no longer serves settles as failed or not allowed with no details: that is an answer, so
/// the mark falls to the play target's name instead of waiting for a logo that never comes.
@Test func aSettledHeaderWithNoDetailsIsKnown() {
    #expect(!LoadingRules.known(header: nil, details: false, failed: false), "no header yet")
    #expect(!LoadingRules.known(header: .loading, details: false, failed: false))
    #expect(LoadingRules.known(header: .loading, details: true, failed: false))
    #expect(LoadingRules.known(header: .ready, details: true, failed: false))
    #expect(LoadingRules.known(header: .failed(reason: "gone"), details: false, failed: false))
    #expect(LoadingRules.known(header: .notAllowed, details: false, failed: false))
    #expect(LoadingRules.known(header: nil, details: false, failed: true), "the view itself failed")
    let art = LoadingRules.art(logo: nil, backdrop: nil, known: true, nameShown: true)
    #expect(LoadingRules.mark(known: art.known, logo: art.logo, loaded: false, done: true) == .name)
}

/// The logo is sized from its drawn box: ArtLoader's scan crops the transparent margins as it decodes, so a wide
/// canvas with a small logo in it fills by the logo's own shape.
@Test func theLogoIsTrimmedToItsDrawnBoxAndSizedByItsShape() throws {
    let ctx = try #require(CGContext(
        data: nil, width: 800, height: 310, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue))
    ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
    ctx.fill(CGRect(x: 170, y: 55, width: 400, height: 200))
    let trimmed = ArtLoader.trimmed(try #require(ctx.makeImage()), context: ctx)
    #expect((trimmed.width, trimmed.height) == (400, 200))
    let ratio = CGFloat(trimmed.width) / CGFloat(trimmed.height)
    // TV: 40 percent of the width; a stacked logo is held by its height.
    let tv = CGSize(width: 1920, height: 1080)
    #expect(abs(LoadingRules.markWidth(ratio: ratio, in: tv, phone: false, deck: false) - 768) < 1e-9)
    #expect(abs(LoadingRules.markWidth(ratio: 1, in: tv, phone: false, deck: false) - 486) < 1e-9)
    // The phone across: 70 percent of the width, held by 60 percent of the height.
    #expect(abs(LoadingRules.markWidth(ratio: 4, in: CGSize(width: 844, height: 390), phone: true, deck: false) - 590.8) < 1e-9)
    #expect(abs(LoadingRules.markWidth(ratio: 2, in: CGSize(width: 844, height: 390), phone: true, deck: false) - 468) < 1e-9)
    #expect(LoadingRules.markWidth(ratio: 0, in: CGSize(width: 844, height: 390), phone: true, deck: false) == 0)
    // The Mac's window: the TV canvas scaled.
    #expect(LoadingRules.scale(CGSize(width: 1280, height: 800)) == 1280.0 / 1920)
    let name = LoadingRules.name(in: tv, phone: false, deck: false)
    #expect(name.points == 120 && abs(name.width - 768) < 1e-9)
    #expect(LoadingRules.name(in: CGSize(width: 844, height: 390), phone: true, deck: false).points == 56)
}

@Test func theWordsAreThePlayersThenTheCoresStageLine() {
    #expect(LoadingRules.lines("Finding peers, 3 so far", caption: "Finding peers, 3 so far") == ["Finding peers, 3 so far"])
    #expect(LoadingRules.lines("Trying again", caption: "Finding peers, 3 so far") == ["Trying again", "Finding peers, 3 so far"])
    #expect(LoadingRules.lines("Getting the stream ready", caption: nil) == ["Getting the stream ready"])
}

@Test func theLayerIsForAStartAndAStallKeepsTheSpinner() {
    #expect(LoadingRules.starting(.waiting(words: true), firstFrame: false))
    #expect(!LoadingRules.starting(.waiting(words: false), firstFrame: true), "a stall after the first frame")
    #expect(!LoadingRules.starting(.waiting(words: true), firstFrame: true), "a source change mid-play")
    #expect(!LoadingRules.starting(.failed, firstFrame: false) && !LoadingRules.starting(.noPick, firstFrame: false))
    #expect(!LoadingRules.starting(.none, firstFrame: true))
}

/// A zap hides the title until What is this?: no logo, no backdrop, its name "Zap".
@Test func aZapHidesTheArtUntilItsReveal() throws {
    let hidden = LoadingRules.art(logo: "https://x/logo.png", backdrop: "https://x/bd.jpg", known: false, nameShown: false)
    #expect(hidden == LoadingArt(logo: nil, backdrop: nil, known: true))
    let shown = LoadingRules.art(logo: "https://x/logo.png", backdrop: "https://x/bd.jpg", known: true, nameShown: true)
    #expect(shown == LoadingArt(logo: "https://x/logo.png", backdrop: "https://x/bd.jpg", known: true))
    let model = try source("Player/PlayerModel.swift")
    let art = try body(of: "var loadingArt: LoadingArt", in: model)
    #expect(art.contains("nameShown: nameShown"), "the art shows in a zap")
    let overlay = try body(of: "private struct StatusOverlay: View", in: try source("Player/PlayerScreen.swift"))
    #expect(overlay.contains(#"name: model.nameShown ? model.route.target.title : "Zap", art: model.loadingArt,"#))
}

/// The player opens its own title view for the art, as Android does, and never says a page shows, so the core asks
/// TMDB and Trakt nothing for it.
@Test func thePlayersTitleViewIsForTheArtOnly() throws {
    let model = try source("Player/PlayerModel.swift")
    #expect(model.contains("titleView = TitleModel(route: TitleRoute(kind: route.target.kind, id: route.target.itemId, name: route.target.title), core: core)"))
    #expect(try body(of: "func run() async", in: model).contains("titleView.start()"))
    #expect(!model.contains("titleView.setVisible"), "the player's title view says the page shows")
}

/// The start draws the layer; a stall after the first frame keeps the spinner; the iPhone's spinner in Play and the
/// words over the controls stay for a stall with the controls up.
@Test func theStartDrawsTheLayerAndAStallTheSpinner() throws {
    let screen = try source("Player/PlayerScreen.swift")
    let overlay = try body(of: "private struct StatusOverlay: View", in: screen)
    let start = try #require(overlay.range(of: "} else if LoadingRules.starting(status, firstFrame: model.firstFrameMs != nil) {"))
    let layer = try #require(overlay.range(of: "LoadingLayer(", range: start.upperBound..<overlay.endIndex))
    let stall = try #require(overlay.range(of: "ProgressView().controlSize(.large).tint(.white)", range: layer.upperBound..<overlay.endIndex))
    #expect(overlay[layer.upperBound..<stall.lowerBound].contains("} else {"), "the stall's spinner is the start's else")
    #expect(overlay.contains("if !spinnerInPlay { ProgressView().tint(.white) }"), "the iPhone's controls lost the words over them")
    #expect(overlay.contains("back: LoadingRules.tv ? nil : back"), "the TV draws a Back its remote already has")
    #expect(overlay.contains(".id(model.route.id)"), "a next episode's start fills on from the last one")
    // The controls wait for the picture: the layer's Back is the one control, and on the TV nothing takes focus.
    #expect(try body(of: "private var controlsShown: Bool", in: screen).contains("&& !starting"))
    // On the TV the invisible catcher stays over a start (Menu cancels, the first press reaches the pill) and brings
    // nothing back until the picture shows.
    #expect(screen.contains("if !controls, model.playback?.phase != \"failed\", !model.showEndCard {"))
    #expect(screen.contains("Button { if !starting { touched(toggle: false) } } label: {"))
    #expect(screen.contains(".onMoveCommand { _ in if !starting { touched(toggle: false) } }"))
    #expect(try body(of: "private func backButton(", in: try source("Player/LoadingLayer.swift")).contains(".accessibilitySortPriority(1)"), "VoiceOver reaches Back first")
    let layerFile = try source("Player/LoadingLayer.swift")
    #expect(layerFile.contains(".modifier(Pulse(on: !reduceMotion))"), "the pulse stops under reduced motion")
    #expect(layerFile.contains("ArtLoader.shared.image(logo, maxPixels: ArtSize.logo)"), "the logo skips the loader's trim")
    #expect(!layerFile.contains(".focused(") && !layerFile.contains("defaultFocus"), "the layer takes focus by itself")
}
