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
