import CoreGraphics
import Foundation
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// The loading layer's rules (design/DECISION.md "Loading", plans/loading-deck-build.md 6a), apart from the drawing so
/// tests read them; Android's LoadingLayer.kt and the web's loading.tsx use the same numbers.
enum LoadingRules {
    /// The faint copy under the solid one.
    static let faint = 0.2
    /// The solid copy's edge is feathered over this share of the mark's width.
    static let feather = 0.06
    /// The backdrop's opacity over the page color.
    static let backdropOpacity = 0.3

    /// tvOS: its screen is the 1920 by 1080 canvas.
    static var tv: Bool {
        #if os(tvOS)
        true
        #else
        false
        #endif
    }

    /// The iPhone lays the layer out at its own sizes; the iPad, the Mac and the TV share the TV canvas's.
    @MainActor static var phone: Bool {
        #if os(iOS)
        UIDevice.current.userInterfaceIdiom == .phone
        #else
        false
        #endif
    }

    /// A start under way: waiting before this source's first frame. A stall mid-play keeps the spinner.
    static func starting(_ status: PlayerStatus, firstFrame: Bool) -> Bool {
        guard case .waiting = status else { return false }
        return !firstFrame
    }

    /// Where the solid copy's edge runs, as shares of the mark's width: solid to `from`, clear from `to`. At 0 nothing
    /// shows, at 1 all of it (the frames' `p * 106 - 6`).
    static func revealEdge(_ fill: Double) -> (from: Double, to: Double) {
        let from = min(max(fill, 0), 1) * (1 + feather) - feather
        return (from, from + feather)
    }

    /// The fill never runs back within one start; once the core is `ready` it has no start progress left, and the
    /// mark is full while the player buffers.
    static func fill(after previous: Double, progress: Double?, ready: Bool) -> Double {
        max(previous, min(max(progress ?? (ready ? 1 : 0), 0), 1))
    }

    /// What fills: the logo; nothing while the details or the logo are on their way (so the name never shows for a
    /// moment and gives way to it); the name with no logo, or one that did not load.
    enum Mark: Equatable { case waiting, logo, name }

    static func mark(known: Bool, logo: String?, loaded: Bool, done: Bool) -> Mark {
        if loaded { return .logo }
        if !known || (logo != nil && !done) { return .waiting }
        return .name
    }

    /// Whether the title's details have answered: they are there, the view failed, or its header settled with none (a
    /// failed or not-allowed title, whose details never come). Only a header still loading, or not yet sent, waits.
    static func known(header: TitleState?, details: Bool, failed: Bool) -> Bool {
        details || failed || header.map { $0 != .loading } == true
    }

    /// The art the layer draws: the title view's logo and backdrop, none in a zap until What is this? (Android's
    /// `backdrop.takeIf { revealed }`). `known` is false while the details are still on their way.
    static func art(logo: String?, backdrop: String?, known: Bool, nameShown: Bool) -> LoadingArt {
        nameShown ? LoadingArt(logo: logo, backdrop: backdrop, known: known) : LoadingArt(logo: nil, backdrop: nil, known: true)
    }

    /// The 1920 by 1080 canvas's scale on TV, the Mac and the iPad: the TV layout sized to the window.
    static func scale(_ size: CGSize) -> CGFloat {
        guard size.width > 0, size.height > 0 else { return 1 }
        return min(size.width / 1920, size.height / 1080)
    }

    /// The logo's width for its shape (`ratio`, width over height): centered, about 40 percent of the width on TV and
    /// desktop (70 on the phone), held by its height when stacked; in the head beside a card, the mock's 360 on the TV
    /// canvas (150 on the phone), held to 140 (48) tall.
    static func markWidth(ratio: CGFloat, in size: CGSize, phone: Bool, deck: Bool) -> CGFloat {
        guard ratio > 0 else { return 0 }
        if deck { return phone ? min(150, 48 * ratio) : min(360, 140 * ratio) * scale(size) }
        let wide = size.width * (phone ? 0.7 : 0.4)
        let tall = size.height * (phone ? 0.6 : 0.45)
        return min(wide, tall * ratio)
    }

    /// The name in display type when there is no logo: its size and the widest it runs.
    static func name(in size: CGSize, phone: Bool, deck: Bool) -> (points: CGFloat, width: CGFloat) {
        if phone { return deck ? (24, 240) : (56, size.width * 0.7) }
        let k = scale(size)
        return deck ? (72 * k, 640 * k) : (120 * k, size.width * 0.4)
    }

    /// The lines under the mark: the player's words, then the core's stage line when it says something else.
    static func lines(_ words: String?, caption: String?) -> [String] {
        [words, caption == words ? nil : caption].compactMap { $0 }
    }
}

/// What the loading layer draws behind and as the mark.
struct LoadingArt: Equatable {
    let logo: String?
    let backdrop: String?
    let known: Bool
}

/// The loading deck's render rules (plans/loading-deck-build.md 1, 2, 6; design/loading-ideas/deck.html), the web's
/// deck-rules.ts: which card shows and when, which of its sections draw and where, the time bar, and the map.
enum DeckRules {
    /// The sections in the order every card draws them, as the approved mock draws each kind: the season strip under
    /// the episode's name, the scores above the lines that name the awards.
    enum Section: CaseIterable, Hashable { case eyebrow, title, strip, body, scores, lines, chips, list, facts, cover, map }

    /// The deck only over a start, never in a zap (its cards would name the title).
    static func shown(_ deck: DeckView?, starting: Bool, zapping: Bool) -> DeckView? {
        starting && !zapping ? deck : nil
    }

    static func present(_ card: DeckCard, _ section: Section) -> Bool {
        switch section {
        case .eyebrow: !card.eyebrow.isEmpty
        case .title: card.title?.isEmpty == false
        case .strip: (card.strip?.count ?? 0) > 0
        case .body: card.body?.isEmpty == false
        case .scores: !card.scores.isEmpty
        case .lines: !card.lines.isEmpty
        case .chips: !card.chips.isEmpty
        case .list: card.list?.rows.isEmpty == false
        case .facts: !card.facts.isEmpty
        case .cover: card.cover != nil
        case .map: card.map != nil
        }
    }

    /// A card's sections in the drawing order, split into the text column and the right one: `split` puts its map
    /// there (or, with no map, its list and facts), `cover` its book cover; `stack` has one column.
    static func sections(_ card: DeckCard) -> (main: [Section], side: [Section]) {
        let all = Section.allCases.filter { present(card, $0) }
        let right: [Section] =
            switch card.layout {
            case "cover": [.cover]
            case "split": all.contains(.map) ? [.map] : [.list, .facts]
            default: []
            }
        return (all.filter { !right.contains($0) }, all.filter { right.contains($0) })
    }

    /// Lines that are the card's whole message (a career moment: no name, no body, no scores) read at title size.
    static func leadLines(_ card: DeckCard) -> Bool {
        card.layout == "stack" && card.title == nil && card.body == nil && card.scores.isEmpty
    }

    /// A new card on screen: what restarts the bar and crossfades. A push of the same card (every second) is not.
    static func cardKey(_ view: DeckView) -> String {
        "\(view.index):\(view.card.kind):\(view.card.eyebrow):\(view.card.title ?? "")"
    }

    /// The thin time bar: hidden once every card has been shown (the last stays) and for a deck of one card.
    static func barShown(_ view: DeckView) -> Bool { !view.hold && view.count > 1 }

    /// The two columns' widths for a card with a right column: the map gets the larger share, a list or facts the
    /// smaller, the cover its own width.
    static func columns(width: CGFloat, gap: CGFloat, side: [Section], cover: CGFloat) -> (main: CGFloat, side: CGFloat) {
        let room = max(width - gap, 0)
        if side == [.cover] { return (max(room - cover, 0), cover) }
        let main = side == [.map] ? room / 2.3 : room * 1.15 / 2.15
        return (main, room - main)
    }

    /// The form the core trims and times the cards for (the `playback` op's `form`).
    static func form(tv: Bool, phone: Bool) -> String { tv ? "tv" : phone ? "phone" : "desktop" }

    /// This device's form: tvOS "tv", the iPhone "phone", the iPad and the Mac "desktop" (the TV layout scaled).
    @MainActor static var form: String { form(tv: LoadingRules.tv, phone: LoadingRules.phone) }

    /// Where the head sits once a card shows, and the card's area, in the whole window (safe areas counted in it).
    /// TV, the Mac and the iPad: the safe area of the TV canvas (80 by 60) scaled, the head right of Back off the TV
    /// (`backRight`, the Back button's right edge; 0 on the TV), the card 190 under the head's top and 70 over the
    /// foot. The phone across: the head right of Back, the card between 70 from the top and the foot, clear of the
    /// cutout; upright, the head under the Back row and the card under it.
    static func placement(full: CGSize, safe: EdgeInsets, phone: Bool, backRight: CGFloat) -> (head: CGPoint, area: CGRect) {
        func area(_ left: CGFloat, _ top: CGFloat, _ right: CGFloat, _ bottom: CGFloat) -> CGRect {
            CGRect(x: left, y: top, width: max(full.width - left - right, 0), height: max(full.height - top - bottom, 0))
        }
        if phone {
            let backTop = safe.top + PhoneFrame.topGap
            if full.height > full.width {
                let side = safe.leading + 20
                let head = CGPoint(x: side, y: backTop + Theme.minTarget + 8)
                return (head, area(side, head.y + 90, safe.trailing + 20, safe.bottom + 30))
            }
            let head = CGPoint(x: backRight + 8, y: backTop)
            return (head, area(max(52, safe.leading + 20), max(70, backTop + 58), max(52, safe.trailing + 20), max(26, safe.bottom + 10)))
        }
        let k = LoadingRules.scale(full)
        let left = max(80 * k, safe.leading)
        let head = CGPoint(x: max(left, backRight + 16), y: max(60 * k, safe.top))
        return (head, area(left, head.y + 190 * k, max(80 * k, safe.trailing), max(60 * k, safe.bottom) + 70 * k))
    }

    /// One land ring (`x, y, x, y, ...` in the map's units) as points in a view `width` wide.
    static func points(_ flat: [Int], map: DeckMap, width: CGFloat) -> [CGPoint] {
        let k = map.w > 0 ? width / CGFloat(map.w) : 0
        return stride(from: 0, to: flat.count - 1, by: 2).map {
            CGPoint(x: CGFloat(flat[$0] - map.x) * k, y: CGFloat(flat[$0 + 1] - map.y) * k)
        }
    }

    /// The land as one path: every ring of three points or more, closed.
    static func land(_ map: DeckMap, width: CGFloat) -> Path {
        var path = Path()
        for ring in map.land {
            let ring = points(ring, map: map, width: width)
            guard ring.count > 2 else { continue }
            path.addLines(ring)
            path.closeSubpath()
        }
        return path
    }

    /// The dashed route through the points that are not the filming place, in their order; none for fewer than two.
    static func route(_ map: DeckMap) -> [DeckPoint] {
        let trail = map.points.filter { !$0.main }
        return map.route && trail.count > 1 ? trail : []
    }
}

/// Sizes on the loading deck: the mock's TV numbers on the 1920 by 1080 canvas, scaled by `k` on the Mac and the iPad
/// (tvOS draws them as they are), or the phone's own (design/loading-ideas/deck.html, the web's player.css).
struct DeckSizes {
    let phone: Bool
    /// The TV canvas's scale (`LoadingRules.scale`).
    let k: CGFloat

    func px(_ tv: CGFloat, _ phone: CGFloat) -> CGFloat { self.phone ? phone : tv * k }

    /// A text size: `px`, never under the caption size, so a small window or an iPad held upright stays readable.
    func text(_ tv: CGFloat, _ phone: CGFloat) -> CGFloat { max(px(tv, phone), Theme.type.caption) }
}
