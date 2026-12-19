import SwiftUI
#if os(iOS)
import UIKit
#endif

/// One subtitle look as the app draws it (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1; the values are the
/// design page's `LOOKS` and `NETFLIX`, design/exploration/subtitle-look-and-sources). Lengths in em are shares of
/// the text's size.
struct LookSpec: Equatable {
    enum Face: Equatable { case inter, system, serif, mono }
    /// What sits behind the text: nothing, a box per line, or one box around the whole cue.
    enum Box: Equatable { case none, line, block }

    /// A soft black shadow: its CSS blur and its drop, in em, and its opacity.
    struct Shadow: Equatable {
        let blur: CGFloat
        var drop: CGFloat = 0
        let opacity: Double
    }

    let face: Face
    let weight: Font.Weight
    /// The text's size as a percent of the picture's own height: on a TV, a Mac and an iPad (`share`), on an
    /// iPhone held across (`phoneShare`).
    let share: CGFloat
    let phoneShare: CGFloat
    let color: Color
    /// A solid black edge around the letters, its width in em; 0 for none.
    var edge: CGFloat = 0
    var shadows: [Shadow] = []
    var box: Box = .none
    var fill: Color = .clear
    /// The box's padding in em: each side, over the text, under it.
    var padSide: CGFloat = 0
    var padTop: CGFloat = 0
    var padBottom: CGFloat = 0
    /// The box's corner radius in em; nil for a capsule.
    var radius: CGFloat? = 0
    /// A hairline light edge on the box (the app's glass).
    var hairline = false
    /// The line height in em, and the extra gap between line boxes.
    let lineHeight: CGFloat
    var gap: CGFloat = 0
    /// The most characters a line holds before it wraps (2.1.4); nil: never wraps (Classic).
    var limit: Int? = 42
    /// A soft dark floor rises from the picture's foot while a line shows (Large).
    var floor = false
    /// Sits at half the default height over the picture's foot (System font).
    var lowered = false
    /// Moves into the film's lower black band when the band holds it (Black band).
    var band = false
    /// Lines set flush left inside the centred block (Mono).
    var flushLeft = false
}

enum SubtitleLooks {
    private static let white = Color.white
    /// rgba(38,38,40): the glass token, flat at 80% where caption views cannot blur (2.1.6).
    private static let glass = Color(red: 38 / 255, green: 38 / 255, blue: 40 / 255).opacity(0.8)

    static func spec(_ look: SubtitleLook) -> LookSpec {
        switch look {
        case .standard:
            LookSpec(face: .inter, weight: .bold, share: 5.6, phoneShare: 6.0, color: white,
                     shadows: [.init(blur: 0.14, opacity: 1), .init(blur: 0.06, opacity: 0.8)], lineHeight: 1.25)
        case .classic:
            // Drawn in the viewer's caption style, as before the looks (`CaptionStyle`): the box and colours are its.
            LookSpec(face: .inter, weight: .medium, share: 4.07, phoneShare: 4.1, color: white.opacity(0.92), box: .line,
                     fill: .black.opacity(0.6), padSide: 0.14, lineHeight: 1.3, limit: nil)
        case .cleanEdge:
            LookSpec(face: .inter, weight: .semibold, share: 5.8, phoneShare: 6.2, color: white, edge: 0.045,
                     shadows: [.init(blur: 0.25, drop: 0.05, opacity: 0.65)], lineHeight: 1.22)
        case .softBox:
            LookSpec(face: .inter, weight: .medium, share: 5.6, phoneShare: 5.9, color: white, box: .block,
                     fill: .black.opacity(0.72), padSide: 0.75, padTop: 0.3, padBottom: 0.36, radius: 0.2, lineHeight: 1.3)
        case .bars:
            LookSpec(face: .inter, weight: .medium, share: 5.9, phoneShare: 6.2, color: white, box: .line, fill: .black,
                     padSide: 0.45, padTop: 0.06, padBottom: 0.1, lineHeight: 1.18)
        case .yellow:
            LookSpec(face: .inter, weight: .semibold, share: 5.8, phoneShare: 6.2, color: Color(red: 1, green: 228 / 255, blue: 107 / 255),
                     edge: 0.065, shadows: [.init(blur: 0.22, drop: 0.06, opacity: 0.7)], lineHeight: 1.22)
        case .system:
            LookSpec(face: .system, weight: .medium, share: 5.6, phoneShare: 6.0, color: white,
                     shadows: [.init(blur: 0.08, drop: 0.04, opacity: 0.9), .init(blur: 0.45, opacity: 0.75), .init(blur: 0.9, opacity: 0.45)],
                     lineHeight: 1.25, lowered: true)
        case .large:
            LookSpec(face: .inter, weight: .bold, share: 6.4, phoneShare: 7.0, color: white,
                     shadows: [.init(blur: 0.12, drop: 0.03, opacity: 0.6)], lineHeight: 1.2, limit: 37, floor: true)
        case .serif:
            LookSpec(face: .serif, weight: .regular, share: 5.9, phoneShare: 6.5, color: Color(red: 246 / 255, green: 239 / 255, blue: 223 / 255),
                     edge: 0.035, shadows: [.init(blur: 0.22, drop: 0.05, opacity: 0.7)], lineHeight: 1.24)
        case .glass:
            LookSpec(face: .inter, weight: .medium, share: 5.6, phoneShare: 5.9, color: white, box: .line, fill: glass,
                     padSide: 0.6, padTop: 0.08, padBottom: 0.12, radius: nil, hairline: true, lineHeight: 1.3, gap: 0.18)
        case .band:
            LookSpec(face: .inter, weight: .medium, share: 4.8, phoneShare: 5.6, color: white, edge: 0.035,
                     shadows: [.init(blur: 0.14, drop: 0.04, opacity: 0.8)], lineHeight: 1.15, band: true)
        case .mono:
            LookSpec(face: .mono, weight: .medium, share: 5.2, phoneShare: 5.4, color: white, box: .block, fill: .black.opacity(0.82),
                     padSide: 0.7, padTop: 0.35, padBottom: 0.4, radius: 0.18, lineHeight: 1.32, limit: 38, flushLeft: true)
        }
    }

    /// The text's size in points before Dynamic Type (2.1.3): the look's share of the picture's own height, times
    /// the profile's Size step and the system caption scale, never under `floor` (an upright phone's small picture).
    static func points(
        _ look: SubtitleLook, pictureHeight: CGFloat, phone: Bool, size: SubtitleSize, captionScale: CGFloat,
        floor: CGFloat = Theme.type.callout
    ) -> CGFloat {
        let spec = spec(look)
        let share = phone ? spec.phoneShare : spec.share
        return max(share / 100 * pictureHeight * CaptionStyle.factor(size) * captionScale, floor)
    }

    /// The look draws itself; false for Classic, and while the viewer's caption style insists on its own
    /// background, window or edge (2.1.5): then the style draws, as it did before the looks.
    static func drawn(_ look: SubtitleLook, systemInsists: Bool) -> Bool {
        look != .classic && !systemInsists
    }

    /// The profile's position for a look: System font sits at half the default (4% over the picture's foot) while
    /// the profile keeps the default.
    static func position(_ look: SubtitleLook, _ position: Int) -> Int {
        spec(look).lowered && position == PlayerLayout.defaultPosition ? PlayerLayout.defaultPosition / 2 : position
    }

    /// Black band: the foot of a block centred in the film's lower black band, when the band holds it with 1% of
    /// the screen to spare; nil when it does not (a 16:9 show, three lines), and the block sits over the picture.
    static func bandFoot(screenHeight: CGFloat, pictureHeight: CGFloat, boxHeight: CGFloat) -> CGFloat? {
        let band = (screenHeight - pictureHeight) / 2
        guard boxHeight > 0, band > boxHeight + screenHeight * 0.01 else { return nil }
        return screenHeight - (band - boxHeight) / 2
    }

    /// Settings' preview (2.6): the look's line larger than life, its share of the still's height 3.6 times over as
    /// the design draws it, so each look reads in a tile.
    static func previewPoints(_ look: SubtitleLook, stillHeight: CGFloat) -> CGFloat {
        spec(look).share * 3.6 / 100 * stillHeight
    }

    /// The preview's sizes, tried largest first until the sample fits its tile on one line.
    static let previewSteps: [CGFloat] = [1, 0.85, 0.7, 0.55, 0.4]
    /// The preview's line sits this share of the still's height over its foot.
    static let previewFoot: CGFloat = 0.1

    /// Dynamic Type on the size, as the app's text follows it (iOS; the TV and the Mac have none). `size` is the
    /// view's own, so a change in Settings redraws the cue on screen.
    @MainActor static func dynamicType(_ points: CGFloat, size: DynamicTypeSize) -> CGFloat {
        #if os(iOS)
        UIFontMetrics(forTextStyle: .title3).scaledValue(
            for: points, compatibleWith: UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(size)))
        #else
        points
        #endif
    }

    /// A look's font: the viewer's caption font (`face`) at the look's weight, else the look's own.
    static func font(_ spec: LookSpec, points: CGFloat, face: String?) -> Font {
        if let face { return Font.custom(face, fixedSize: points).weight(spec.weight) }
        switch spec.face {
        case .inter: return Font.custom("Inter", fixedSize: points).weight(spec.weight)
        case .system: return .system(size: points, weight: spec.weight)
        case .serif: return .system(size: points, weight: spec.weight, design: .serif)
        case .mono: return .custom("IBMPlexMono-Medium", fixedSize: points)
        }
    }
}

/// The line limit (2.1.4, apps/shared/cue-wrap-vectors.json): a line over the look's limit wraps greedily at
/// spaces, each line holding as many words as fit; the file's breaks stay; a word longer than the limit stands
/// alone; a line with no space (CJK) and a positioned cue are left as they are; tags such as <i> do not count. Apple
/// counts grapheme clusters.
enum CueWrap {
    static func wrap(_ text: String, limit: Int?, positioned: Bool = false) -> String {
        guard let limit, !positioned else { return text }
        return text.split(separator: "\n", omittingEmptySubsequences: false)
            .map { line(String($0), limit) }
            .joined(separator: "\n")
    }

    /// The characters a reader sees: tags left out.
    static func visible(_ text: some StringProtocol) -> Int {
        String(text).replacing(/<[^<>]*>/, with: "").count
    }

    private static func line(_ text: String, _ limit: Int) -> String {
        guard visible(text) > limit, text.contains(" ") else { return text }
        var lines: [String] = []
        for word in text.split(separator: " ") {
            if let last = lines.last, visible(last) + 1 + visible(word) <= limit {
                lines[lines.count - 1] = last + " " + word
            } else {
                lines.append(String(word))
            }
        }
        return lines.joined(separator: "\n")
    }
}

/// A cue drawn in a look at `points` (after Dynamic Type): wrapped at the look's limit, each line on its own box
/// (line looks) or all in one (block looks, and One box for two lines). The player and Settings' previews both
/// draw with it, so a preview is what plays.
struct LookLines: View {
    let text: String
    let look: SubtitleLook
    let points: CGFloat
    /// The viewer's picked caption face, which wins over the look's.
    var face: String?
    /// Lines a block around them draws already (One box): no box of their own.
    var unboxed = false

    var body: some View {
        let spec = SubtitleLooks.spec(look)
        let lines = CueWrap.wrap(text, limit: spec.limit).components(separatedBy: "\n")
        VStack(alignment: spec.flushLeft ? .leading : .center, spacing: spacing(spec)) {
            ForEach(lines.indices, id: \.self) { index in
                glyphs(lines[index], spec)
                    .modifier(LookBox(spec: spec, points: points, on: spec.box == .line && !unboxed))
            }
        }
        .modifier(LookBox(spec: spec, points: points, on: spec.box == .block && !unboxed))
    }

    /// The gap between lines: the look's line height over the text's own (about 1.2 em), less a line box's padding,
    /// so Broadcast bars meet and Glass pills keep their gap.
    private func spacing(_ spec: LookSpec) -> CGFloat {
        let pad = spec.box == .line && !unboxed ? spec.padTop + spec.padBottom : 0
        return (spec.lineHeight - 1.2 - pad + spec.gap) * points
    }

    private func glyphs(_ line: String, _ spec: LookSpec) -> some View {
        let text = Text(line).font(SubtitleLooks.font(spec, points: points, face: face))
        let edge = spec.edge * points
        return text
            .foregroundStyle(spec.color)
            .multilineTextAlignment(spec.flushLeft ? .leading : .center)
            .fixedSize(horizontal: false, vertical: true)
            // The edge: the letters in black under them, eight ways round.
            .background {
                if edge > 0 {
                    ForEach(0..<8, id: \.self) { step in
                        let angle = Double(step) * .pi / 4
                        text.foregroundStyle(.black)
                            .multilineTextAlignment(spec.flushLeft ? .leading : .center)
                            .offset(x: cos(angle) * edge, y: sin(angle) * edge)
                    }
                }
            }
            .modifier(LookShadows(shadows: spec.shadows, points: points))
    }
}

/// One box (plans/dual-subtitles.md 4 E) in a look: both lines in the look's own box, or Soft box's for a look
/// with none.
struct LookOneBox: ViewModifier {
    let on: Bool
    let look: SubtitleLook
    let points: CGFloat

    func body(content: Content) -> some View {
        let spec = SubtitleLooks.spec(look)
        content.modifier(LookBox(spec: spec.box == .none ? SubtitleLooks.spec(.softBox) : spec, points: points, on: on))
    }
}

/// The look's soft shadows, each a CSS blur in em (SwiftUI's radius is about half of it). Each is cast by the glyphs
/// alone, as CSS draws a text-shadow list: one folded over another would blur and darken the ones before it.
struct LookShadows: ViewModifier {
    let shadows: [LookSpec.Shadow]
    let points: CGFloat

    func body(content: Content) -> some View {
        ZStack {
            ForEach(shadows.indices, id: \.self) { i in
                let s = shadows[i]
                content.shadow(color: .black.opacity(s.opacity), radius: s.blur * points / 2, x: 0, y: s.drop * points)
                    .accessibilityHidden(true)
            }
            content
        }
    }
}

/// A look's box around a line or a whole cue: its padding, corners, fill and hairline edge.
private struct LookBox: ViewModifier {
    let spec: LookSpec
    let points: CGFloat
    let on: Bool

    func body(content: Content) -> some View {
        if on {
            content
                .padding(.horizontal, spec.padSide * points)
                .padding(.top, spec.padTop * points)
                .padding(.bottom, spec.padBottom * points)
                .background { shape.fill(spec.fill) }
                .overlay { if spec.hairline { shape.stroke(.white.opacity(0.1), lineWidth: 1) } }
        } else {
            content
        }
    }

    private var shape: AnyShape {
        spec.radius.map { AnyShape(RoundedRectangle(cornerRadius: $0 * points, style: .continuous)) } ?? AnyShape(Capsule())
    }
}

