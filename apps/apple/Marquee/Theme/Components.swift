import SwiftUI

/// Remote artwork with a calm placeholder; it fades in unless it was cached.
struct ArtImage: View {
    let url: String?
    /// Loaded when `url` does not: a cover's addon poster when RPDB has no image for the id (404).
    var fallbackURL: String?
    var mode: ContentMode = .fill
    var maxPixels = ArtSize.poster
    /// Shown in the display face when there is no art or it cannot load.
    var fallback: String?
    /// The part of filled art that stays in the frame: `.top` keeps a poster's upper part in a 16:9 card.
    var alignment: Alignment = .center
    /// Drawn until the picture lands (an image already in the cache: a large cover's small poster), so the box
    /// never shows blank.
    var under: String? = nil
    /// Told when neither `url` nor `fallbackURL` loads (a page that has another layout for it).
    var onMissing: (() -> Void)? = nil
    @State private var art: DecodedArt?
    @State private var underArt: DecodedArt?
    @State private var missing = false
    /// Decoded art this view drew from memory for `url`, held so a later eviction never blanks it. Not state: holding
    /// it redraws nothing; it counts only while `url` is still the one it was drawn for.
    @State private var held = Held()

    final class Held {
        var url: String?
        var art: DecodedArt?
    }

    /// The picture at `url` when it is decoded already.
    private var cached: DecodedArt? {
        url.flatMap(URL.init(string:)).flatMap { ArtLoader.shared.cached($0, maxPixels: maxPixels) }
    }

    var body: some View {
        // The art is an overlay so its natural size never reaches layout: a
        // filled image is wider than its frame, and letting that through made
        // the title page grow without end.
        Theme.Palette.surface
            .overlay(alignment: alignment) {
                // The current url's picture first: a cached one, or the one this view held for it; else the last load.
                if let art = cached ?? (held.url == url ? held.art : nil) ?? art {
                    Image(decorative: art.image, scale: 1)
                        .resizable()
                        .aspectRatio(contentMode: mode)
                        // One view per picture: a new one (the hero's backdrop turned into TMDB's scene frame)
                        // fades in as the last one fades out, never a cut.
                        .id(ObjectIdentifier(art))
                        .transition(.opacity)
                } else if let underArt {
                    Image(decorative: underArt.image, scale: 1)
                        .resizable()
                        .aspectRatio(contentMode: mode)
                } else if missing, let fallback {
                    Text(fallback)
                        .display(Theme.type.headline)
                        .foregroundStyle(Theme.Palette.text.opacity(0.85))
                        .multilineTextAlignment(.center)
                        .padding(Theme.Space.xs)
                        // Centered whatever part of the art `alignment` keeps.
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .clipped()
            .task(id: under) {
                let maxPixels = maxPixels
                underArt = await ArtLoader.shared.image(under, maxPixels: maxPixels)
            }
            .task(id: [url, fallbackURL]) {
                // Already decoded: drawn from the first frame, with nothing to set (a scroll back used to load, set and
                // fade every card again, one update each).
                if let hit = cached {
                    (held.url, held.art) = (url, hit)
                    if art != nil, art !== hit { art = nil }
                    if missing { missing = false }
                    return
                }
                #if MARQUEE_WALK
                if NavWalk.off(.art) { return }
                #endif
                (held.url, held.art) = (nil, nil)
                missing = false
                let start = ContinuousClock.now
                let maxPixels = maxPixels
                let loaded = await ArtLoader.firstLoaded([url, fallbackURL]) { await ArtLoader.shared.image($0, maxPixels: maxPixels) }
                withAnimation(reveal(since: start)) {
                    art = loaded
                    missing = loaded == nil
                }
                if loaded == nil, !Task.isCancelled { onMissing?() }
            }
    }
}

extension ArtLoader {
    /// Art for a core URL string, or nil for a missing or bad URL.
    func image(_ url: String?, maxPixels: Int) async -> DecodedArt? {
        guard let url = url.flatMap(URL.init(string:)) else { return nil }
        return await image(url, maxPixels: maxPixels)
    }

    /// The decoded art for a core URL string already in memory, or nil.
    nonisolated func cached(_ url: String?, maxPixels: Int) -> DecodedArt? {
        url.flatMap(URL.init(string:)).flatMap { cached($0, maxPixels: maxPixels) }
    }
}

/// A short fade for art that had to load; none for memory hits.
func reveal(since start: ContinuousClock.Instant) -> Animation? {
    ContinuousClock.now - start > .milliseconds(50) ? .easeOut(duration: 0.25) : nil
}

/// The focus ring with a dark halo, the focus mark from the design system. It
/// keeps 3:1 contrast on any artwork and never relies on color alone: the key
/// blue on the Mac (Apple's keyboard ring), white on tvOS, which has no key
/// color and keeps its v2 ring (design/DECISION.md).
struct FocusRing<S: InsettableShape>: ViewModifier {
    let shape: S
    let active: Bool

    private static var color: Color { FocusRule.ring == .key ? Theme.Palette.key : Theme.Palette.accent }

    func body(content: Content) -> some View {
        content.overlay {
            // tvOS and macOS only: iOS keeps no TV-style ring, and the system
            // draws its own indicator for keyboard users. On the Mac only for
            // keyboard navigation, never for a click (FocusRule).
            if FocusRule.shown(focused: active, keyboardNavigation: KeyboardNavigation.on), !touch {
                shape.inset(by: -(3 + Theme.Focus.ring))
                    .strokeBorder(Self.color, lineWidth: Theme.Focus.ring)
                    .shadow(color: Theme.Palette.halo, radius: Theme.Focus.halo / 2)
                    .allowsHitTesting(false)
            }
        }
    }
}

#if os(iOS)
let touch = true
#else
let touch = false
#endif

/// What a card shows of its state: focus rings its art; under the Mac's pointer the art takes
/// tv.apple.com's grey hover scrim instead of a lift.
struct CardState: Equatable {
    var focused = false
    var hovered = false
}

extension EnvironmentValues {
    @Entry var card = CardState()
}

/// Shared interaction state for cards and pills: focus (tvOS, keyboard),
/// hover (macOS, iPad pointer) and press.
extension View {
    /// The pressed state on a touch screen: a grey veil at a fifth over the
    /// control's shape, as Android has it. It shows with Reduce Motion too,
    /// where the press scale does not. Focus and the pointer have their own
    /// states, so only iOS gets it.
    @ViewBuilder func pressVeil(_ shape: some Shape, pressed: Bool) -> some View {
        #if os(iOS)
        overlay { shape.fill(Color.gray.opacity(pressed ? 0.2 : 0)).allowsHitTesting(false) }
        #else
        self
        #endif
    }
}

private struct Interactive<S: InsettableShape>: View {
    let configuration: ButtonStyleConfiguration
    let shape: S
    let focusScale: CGFloat
    let content: AnyView
    /// A card: its art carries the ring (`cardArt`) and the card lifts.
    var card = false
    /// Lifted as a focused card is, without the ring: Discover's selected poster.
    var lifted = false

    @KeyboardFocused private var focused
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovered = false

    var body: some View {
        content
            .environment(\.card, CardState(focused: focused, hovered: hovered))
            .pressVeil(shape, pressed: configuration.isPressed)
            .modifier(FocusRing(shape: shape, active: focused && !card))
            .brightness(hovered && !focused && !card ? 0.04 : 0)
            .scaleEffect(reduceMotion ? 1 : scale, anchor: card ? .bottom : .center)
            // A card lifts for focus; the pointer only greys its art, as tv.apple.com.
            .offset(y: card && !reduceMotion && (focused || lifted) ? -6 : 0)
            .animation(Theme.Motion.focus, value: focused)
            .animation(Theme.Motion.focus, value: lifted)
            .animation(Theme.Motion.focus, value: hovered)
            .animation(Theme.Motion.focus, value: configuration.isPressed)
            #if os(macOS)
            // Every move over the card, so a pointer that moves inside a card a scroll brought under it lights it.
            .onContinuousHover { phase in
                var inside = false
                if case .active = phase { inside = true }
                #if MARQUEE_WALK
                NavWalk.hoverCalls += 1
                if NavWalk.off(.hover) { return }
                if NavWalk.off(.hoverfix) { if hovered != inside { hovered = inside }; return }
                #endif
                let next = CardHover.next(hovered: hovered, inside: inside, pointerMoved: inside && PointerRest.moved())
                if next != hovered { hovered = next }
            }
            #elseif os(iOS)
            .onHover { hovered = $0 }
            #endif
    }

    private var scale: CGFloat {
        if configuration.isPressed { return 0.97 }
        if focused || lifted { return focusScale }
        return hovered && !card ? 1.03 : 1
    }
}

/// A card under the pointer lights only once the pointer moves over it: one a scroll carries under a resting pointer
/// stays unlit (a trackpad scroll under the pointer lit and faded a card on every step), and lights at the pointer's
/// next move. It goes out when the pointer leaves.
enum CardHover {
    static func next(hovered: Bool, inside: Bool, pointerMoved: Bool) -> Bool {
        inside && (hovered || pointerMoved)
    }
}

#if os(macOS)
/// Whether the pointer moved since the last hover a card heard: a card under a pointer that stayed put came under it
/// by scrolling.
@MainActor enum PointerRest {
    private static var last: NSPoint?

    static func moved(to now: NSPoint = NSEvent.mouseLocation) -> Bool {
        defer { last = now }
        return now != last
    }
}
#endif

/// Poster, still and settings cards.
struct CardButtonStyle: ButtonStyle {
    /// A corner radius rings the whole card; nil leaves the ring to its art.
    var radius: CGFloat?
    var scale = Theme.Focus.scaleCard
    /// Discover's selected poster: the focus lift, no ring.
    var lifted = false

    func makeBody(configuration: Configuration) -> some View {
        Interactive(
            configuration: configuration,
            shape: RoundedRectangle(cornerRadius: radius ?? Theme.Radius.m, style: .continuous),
            focusScale: scale,
            content: AnyView(configuration.label),
            card: radius == nil,
            lifted: lifted
        )
    }
}

extension View {
    /// A card's art: rounded, Apple's inner keyline (white at 25 percent) so dark
    /// art never melts into the page, and the focus ring.
    func cardArt(radius: CGFloat = Theme.Radius.m) -> some View {
        modifier(CardArt(radius: radius))
    }
}

private struct CardArt: ViewModifier {
    #if os(tvOS)
    static let keyline: CGFloat = 1
    #else
    static let keyline: CGFloat = 0.5
    #endif
    let radius: CGFloat
    @Environment(\.card) private var card

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .clipShape(shape)
            .overlay {
                // tv.apple.com's hover over the art (scrim.hover).
                if card.hovered && !card.focused { shape.fill(Theme.Scrim.hover).allowsHitTesting(false) }
            }
            .overlay { shape.strokeBorder(Theme.Palette.lineStrong, lineWidth: CardArt.keyline).allowsHitTesting(false) }
            .modifier(FocusRing(shape: shape, active: card.focused))
    }
}

/// A card's name under its art: weight 600 in the text color, which focus and
/// hover never change (the art lifts instead).
struct CardTitle: View {
    let text: String
    var size = Theme.type.callout
    var lines = 1

    var body: some View {
        Text(text)
            .textFont(size, weight: .semibold, relativeTo: .callout)
            .foregroundStyle(Theme.Palette.text)
            .lineLimit(lines)
            .multilineTextAlignment(.leading)
    }
}

/// Capsule buttons. `prominent` is the one primary action on a screen: the
/// white pill, its label black at 88 percent, weight 600. The rest are the
/// secondary: the 16 percent fill with no edge and a pure white label, which
/// keeps 4.5:1 over art on the backdrop's ramp.
struct PillButtonStyle: ButtonStyle {
    var prominent = false
    /// A sheet's primary off the TV: `keyFill` blue with a white label (DECISION.md, Key color).
    var key = false
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        Interactive(
            configuration: configuration,
            shape: Capsule(),
            focusScale: Theme.Focus.scaleTile,
            content: AnyView(
                configuration.label
                    .labelFont(Self.label)
                    .labelStyle(PillLabelStyle())
                    .foregroundStyle(key ? Theme.Palette.onKey : prominent ? Theme.Palette.onPrimary : .white)
                    .padding(.horizontal, Self.horizontal)
                    .padding(.vertical, Self.vertical)
                    .background {
                        if key {
                            Capsule().fill(Theme.Palette.keyFill)
                        } else if prominent {
                            Capsule().fill(Theme.Palette.primary).shadow(color: .black.opacity(0.28), radius: 8, y: 3)
                        } else {
                            SecondaryFill(shape: Capsule())
                        }
                    }
                    .contentShape(Capsule())
                    .opacity(enabled ? 1 : 0.55)
            )
        )
    }

    #if os(tvOS)
    static let label = Theme.type.headline
    static let horizontal: CGFloat = 32
    static let vertical: CGFloat = 18
    #elseif os(macOS)
    // tv.apple.com's 40 pt button row: a 15 pt label 30 from each side (the desktop frames' .btn).
    static let label: CGFloat = 15
    static let horizontal: CGFloat = 30
    static let vertical: CGFloat = 10.5
    #else
    static let label = Theme.type.headline
    static let horizontal: CGFloat = 20
    static let vertical: CGFloat = 13
    #endif
}

/// A sign-in provider's own button where the provider draws it (design/DECISION.md, design/marks/README.md), at the
/// pill's size: Google's dark theme (fill #131314, a 1 pt #8E918F stroke inside, an #E3E3E3 title, the G on white)
/// and Facebook's #1877F2 with its white mark and title. Other providers keep the pill.
struct ProviderButtonStyle: ButtonStyle {
    let provider: String

    static func draws(_ provider: String) -> Bool { provider == "google" || provider == "facebook" }

    func makeBody(configuration: Configuration) -> some View {
        let google = provider == "google"
        return Interactive(
            configuration: configuration,
            shape: Capsule(),
            focusScale: Theme.Focus.scaleTile,
            content: AnyView(
                HStack(spacing: 10) {
                    mark
                    configuration.label
                }
                .labelFont(PillButtonStyle.label)
                .foregroundStyle(google ? Self.googleTitle : .white)
                .padding(.horizontal, PillButtonStyle.horizontal)
                .padding(.vertical, PillButtonStyle.vertical)
                .background { Capsule().fill(google ? Self.googleFill : Self.facebookFill) }
                .overlay { if google { Capsule().strokeBorder(Self.googleStroke, lineWidth: 1) } }
                .contentShape(Capsule())
            )
        )
    }

    @ViewBuilder private var mark: some View {
        if provider == "google" {
            Image("mark-google").resizable().frame(width: 14, height: 14).padding(3).background(Circle().fill(.white))
        } else {
            Image("mark-facebook").resizable().frame(width: 20, height: 20)
        }
    }

    static let googleFill = Color(red: 19 / 255, green: 19 / 255, blue: 20 / 255)
    static let googleStroke = Color(red: 142 / 255, green: 145 / 255, blue: 143 / 255)
    static let googleTitle = Color(red: 227 / 255, green: 227 / 255, blue: 227 / 255)
    static let facebookFill = Color(red: 24 / 255, green: 119 / 255, blue: 242 / 255)
}

/// The width of a control's edge: 2 pt on TV, 1.5 pt elsewhere.
#if os(tvOS)
let edgeWidth: CGFloat = 2
#else
let edgeWidth: CGFloat = 1.5
#endif

/// A round button with its word under the circle (Details, Trailer,
/// Versions): the secondary's fill in a circle, no edge. `on` marks a state
/// that holds, like In Library: a lighter fill, never the ring (the ring
/// means focus).
struct RoundButtonStyle: ButtonStyle {
    var on = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label.labelStyle(RoundLabelStyle(on: on, pressed: configuration.isPressed))
    }
}

private struct RoundLabelStyle: LabelStyle {
    let on: Bool
    let pressed: Bool

    func makeBody(configuration: Configuration) -> some View {
        RoundLabel(icon: configuration.icon, title: configuration.title, on: on, pressed: pressed)
    }
}

private struct RoundLabel<Icon: View, Title: View>: View {
    let icon: Icon
    let title: Title
    let on: Bool
    let pressed: Bool
    @KeyboardFocused private var focused
    @Environment(\.isEnabled) private var enabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovered = false

    var body: some View {
        VStack(spacing: Self.gap) {
            icon
                // Pure white over art, as every secondary label (the glass check).
                .foregroundStyle(.white)
                .frame(width: Self.size, height: Self.size)
                .background(SecondaryFill(shape: Circle(), on: on))
                .pressVeil(Circle(), pressed: pressed)
                .modifier(FocusRing(shape: Circle(), active: focused))
                .scaleEffect(reduceMotion ? 1 : pressed ? 0.95 : focused ? Theme.Focus.scaleCard : 1)
            title
                .textFont(Self.word, weight: Font.Weight(token: Theme.Weight.label), relativeTo: .caption)
                .foregroundStyle(focused || hovered ? Theme.Palette.text : Theme.Palette.muted)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .opacity(enabled ? 1 : 0.55)
        .contentShape(Rectangle())
        .animation(Theme.Motion.focus, value: focused)
        .animation(Theme.Motion.focus, value: hovered)
        .animation(Theme.Motion.focus, value: pressed)
        #if !os(tvOS)
        .onHover { hovered = $0 }
        #endif
    }

    #if os(tvOS)
    private static var size: CGFloat { 72 }
    private static var word: CGFloat { Theme.type.caption }
    private static var gap: CGFloat { 10 }
    #elseif os(macOS)
    private static var size: CGFloat { 48 }
    private static var word: CGFloat { 13 }
    private static var gap: CGFloat { 8 }
    #else
    private static var size: CGFloat { 44 }
    private static var word: CGFloat { 12 }
    private static var gap: CGFloat { 6 }
    #endif
}

extension View {
    /// A text field's box: the surface fill and edge, the edge turning accent
    /// while focused, and on TV, where a field is a focus stop like a button,
    /// the shared focus ring.
    func fieldChrome(focused: Bool) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.s, style: .continuous)
        return background(shape.fill(Theme.Palette.surface))
            .overlay(shape.strokeBorder(focused ? Theme.Palette.accent : Theme.Palette.control, lineWidth: focused ? 2 : 1))
            .modifier(FocusRing(shape: shape, active: focused))
            .animation(Theme.Motion.focus, value: focused)
    }
}

/// TV: words with no action of their own (a movie's facts, About, the hidden
/// versions) take focus, ringed, so the page scrolls to them: a remote
/// scrolls only by moving focus. Elsewhere they stay plain.
struct ReadableOnTV: ViewModifier {
    @FocusState private var focused: Bool

    func body(content: Content) -> some View {
        #if os(tvOS)
        content
            .focusable()
            .focused($focused)
            .modifier(FocusRing(shape: RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous), active: focused))
        #else
        content
        #endif
    }
}

/// A control drawn by its own label (a settings row, a door, a key, a
/// transport glyph, an OSD menu): the shared focus ring, halo and lift on TV
/// and with a Mac keyboard, the press veil on a touch screen. Anything a
/// remote can focus uses this or another style here, never `.plain`, which
/// draws no focus mark on tvOS.
struct FocusPlainStyle<S: InsettableShape>: ButtonStyle {
    let shape: S
    var scale = Theme.Focus.scaleTile
    /// The tap area's least height: words drawn smaller than a target keep one around them.
    var minHeight: CGFloat = 0

    func makeBody(configuration: Configuration) -> some View {
        Interactive(
            configuration: configuration, shape: shape, focusScale: scale,
            content: AnyView(configuration.label.frame(minHeight: minHeight).contentShape(shape)))
    }
}

extension ButtonStyle where Self == FocusPlainStyle<RoundedRectangle> {
    /// A row or a door: the ring follows the card's corners.
    static var row: Self { FocusPlainStyle(shape: RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous)) }
}

extension ButtonStyle where Self == FocusPlainStyle<Circle> {
    /// A round control (keypad key, transport, the player's Back).
    static var round: Self { FocusPlainStyle(shape: Circle(), scale: Theme.Focus.scaleCard) }
}

extension ButtonStyle where Self == FocusPlainStyle<Capsule> {
    /// Words as a link ("More", "Browse first", "Get a key"); on a touch screen at least a target tall (QA r5, R5-27:
    /// the title's More was 14 pt).
    static var textLink: Self {
        #if os(iOS)
        FocusPlainStyle(shape: Capsule(), minHeight: Theme.minTarget)
        #else
        FocusPlainStyle(shape: Capsule())
        #endif
    }
}

/// A destructive action as words in the error token: no fill, never the
/// accent, so it cannot pass for the primary. Same height as a pill.
struct DestructiveTextStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        Interactive(
            configuration: configuration,
            shape: Capsule(),
            focusScale: Theme.Focus.scaleTile,
            content: AnyView(
                configuration.label
                    .labelFont(Theme.type.headline)
                    .labelStyle(PillLabelStyle())
                    .foregroundStyle(enabled ? Theme.Palette.bad : Theme.Palette.muted)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
                    .contentShape(Capsule())
            )
        )
    }
}

struct PillLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 8) {
            configuration.icon.imageScale(.medium)
            configuration.title
        }
    }
}

/// Every sideways strip of cards (Home's rows, More like this, episodes, cast). A swipe, a drag or a trackpad flick
/// comes to rest with a card on the page's text column, `inset` in from the strip's edge, never between two cards
/// (the owner, 2026-10-28), as the Apple TV app's shelves do. TV scrolls by focus and keeps its own behaviour.
struct Shelf<Content: View>: View {
    var spacing: CGFloat
    /// The page's text column, from the strip's leading edge: the first card's place, and where each swipe ends.
    var inset: CGFloat = 0
    /// Room above and below for the lift and the focus ring, which the strip draws past its own frame.
    var room: CGFloat = 0
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView(.horizontal) {
            LazyHStack(alignment: .top, spacing: spacing) { content }
                .scrollTargetLayout()
                .padding(.vertical, room)
        }
        // A margin, not padding: the snap lines a card up with the margin, where padding would put it at the edge.
        .contentMargins(.horizontal, inset, for: .scrollContent)
        #if !os(tvOS)
        .scrollTargetBehavior(.viewAligned)
        #endif
        .scrollIndicators(.hidden)
        .scrollClipDisabled()
        .naturalHeight()
        .padding(.vertical, -room)
    }
}

/// A sideways strip at its own height, asked always the same way: a page's lazy stack sizes every strip above and
/// around the screen on each scroll step at heights that change, and a horizontal scroll view measured its cards for
/// each one. Asked at the width alone, the strip's size is SwiftUI's cached one until something in it changes (a
/// larger text size, a taller card realized), which measures it again.
struct NaturalHeight: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let width = proposal.width else { return subviews.first?.sizeThatFits(proposal) ?? .zero }
        let height = subviews.first?.sizeThatFits(ProposedViewSize(width: width, height: nil)).height ?? 0
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }

    // No alignment guides of its own: the default asks the strip for its guides, which measures its cards.
    func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) -> CGFloat? { nil }
    func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) -> CGFloat? { nil }
}

extension View {
    func naturalHeight() -> some View { NaturalHeight { self } }
}

/// Lays children out left to right, wrapping onto new lines when they do not fit.
/// Builds `make` in a body of its own, when SwiftUI asks, not inside the body that names it: a long page's parts then
/// never stack up in one call (Settings' body overflowed the iPhone's main stack in a Debug build, QA r5, R5-26).
struct Deferred<Content: View>: View {
    let make: () -> Content

    init(@ViewBuilder _ make: @escaping () -> Content) {
        self.make = make
    }

    var body: some View { make() }
}

/// Its children stacked over its whole frame, later ones on top, as a ZStack that fills. It takes its size from the
/// proposal and never asks its children: a ZStack of whole places answered every minimum-size question (a safe-area
/// inset's, the Mac window's) by measuring each place's pages and their scroll views, on every update.
struct Fill: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions(by: .zero)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for subview in subviews {
            subview.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
        }
    }

    // No alignment guides of its own: the default asks every child for its guides, which measures it.
    func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) -> CGFloat? { nil }
    func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) -> CGFloat? { nil }
}

struct FlowRow: Layout {
    var spacing: CGFloat = 12
    /// Each line centered in the row (the iPhone title's secondaries), else from the leading edge.
    var centered = false
    /// Each item centered on its line's height (a label beside taller chips), else at the line's top.
    var middle = false

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let frames = place(subviews, width: proposal.width ?? .infinity)
        return CGSize(width: frames.map(\.maxX).max() ?? 0, height: frames.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let frames = place(subviews, width: bounds.width)
        // A line's shift to center it: the room its last frame leaves.
        let ends = Dictionary(frames.map { ($0.minY, $0.maxX) }, uniquingKeysWith: max)
        let heights = Dictionary(frames.map { ($0.minY, $0.height) }, uniquingKeysWith: max)
        for (subview, frame) in zip(subviews, frames) {
            let shift = centered ? (bounds.width - (ends[frame.minY] ?? bounds.width)) / 2 : 0
            let drop = middle ? ((heights[frame.minY] ?? frame.height) - frame.height) / 2 : 0
            subview.place(at: CGPoint(x: bounds.minX + frame.minX + shift, y: bounds.minY + frame.minY + drop), proposal: ProposedViewSize(frame.size))
        }
    }

    private func place(_ subviews: Subviews, width: CGFloat) -> [CGRect] {
        var frames: [CGRect] = []
        var x: CGFloat = 0, y: CGFloat = 0, line: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                (x, y, line) = (0, y + line + spacing, 0)
            }
            frames.append(CGRect(origin: CGPoint(x: x, y: y), size: size))
            x += size.width + spacing
            line = max(line, size.height)
        }
        return frames
    }
}

extension View {
    /// Lets the user copy a code or release name; tvOS has no text selection.
    func selectableText() -> some View {
        #if os(tvOS)
        self
        #else
        textSelection(.enabled)
        #endif
    }

    /// Out of reach under a scrim: no click, key, scroll or VoiceOver gets in
    /// (plans/design-v3-phase3-apple.md 2.3).
    func inert(_ on: Bool) -> some View {
        disabled(on).allowsHitTesting(!on).scrollDisabled(on).accessibilityHidden(on)
    }
}

/// Thin progress bar for partly watched items: Apple's white fill on a dark
/// track (web `.prog`), so it reads on any art. Every progress bar takes these two.
struct ProgressLine: View {
    static let track = Color.black.opacity(0.55)
    static let fill = Color.white
    let value: Double

    var body: some View {
        GeometryReader { geo in
            Capsule().fill(Self.track)
                .overlay(alignment: .leading) {
                    Capsule().fill(Self.fill).frame(width: geo.size.width * min(max(value, 0), 1))
                }
        }
        .frame(height: 4)
        .accessibilityLabel("Progress")
        .accessibilityValue(Text(value, format: .percent.precision(.fractionLength(0))))
    }
}

/// Says something to VoiceOver now (an install's result, a list that came in).
func announce(_ words: String) {
    AccessibilityNotification.Announcement(words).post()
    #if DEBUG
    // Every announcement goes through here: a walk reads them from the log
    // where no screen reader runs (the simulator has none).
    coreLog.named { $0.notice("debug: announce \(words, privacy: .public)") }
    #endif
}

/// What a spoken `StateLine` says: its words when they are new and it is on screen, nothing for a
/// redraw of the words it already said or for a line out of sight.
func spokenLine(last: String?, current: String, audible: Bool = true) -> String? {
    audible && !current.isEmpty && current != last ? current : nil
}

/// A short explanation for an empty or failed state, as text on the page at
/// 64 percent (design/DECISION.md, States), with an optional fix as a secondary
/// pill. It wraps rather than cut a reason off, and the fix moves under the
/// reason when the two do not fit side by side.
struct StateLine: View {
    let symbol: String
    let text: String
    var action: (title: String, run: () -> Void)?
    /// What VoiceOver says for the action when its word alone does not say what it acts on ("Try again for Severance").
    var actionSpoken: String?
    /// True only where the fix is the page's one action and so its primary.
    var primary = false
    /// Says its words to VoiceOver when it appears and whenever they change (a status or failure the
    /// user would otherwise never hear). Off by default: most lines sit on a page the user just opened.
    var spoken = false
    @State private var lastSpoken: String?
    @Environment(\.tabShown) private var tabShown
    /// On screen now: a line under a pushed page or the player, or in a place out of sight, stays silent.
    @State private var onScreen = false

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Theme.Space.s) { reason; fix }
            VStack(alignment: .leading, spacing: Theme.Space.s) { reason; fix }
        }
        .onAppear { onScreen = true; speak() }
        .onDisappear { onScreen = false }
        .onChange(of: text) { speak() }
        // What came in while away is said once on return (`spokenLine` keeps a repeat quiet).
        .onChange(of: tabShown) { speak() }
    }

    private var reason: some View {
        Label(text, glyph: symbol)
            .textFont(Theme.type.callout, relativeTo: .callout)
            .foregroundStyle(Theme.Palette.dim)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func speak() {
        guard spoken, let words = spokenLine(last: lastSpoken, current: text, audible: tabShown && onScreen) else { return }
        lastSpoken = words
        announce(words)
    }

    @ViewBuilder private var fix: some View {
        if let action {
            Button(action.title, action: action.run)
                .buttonStyle(PillButtonStyle(prominent: primary))
                .accessibilityLabel(actionSpoken ?? action.title)
        }
    }
}

extension View {
    /// A card on the page: a flat `surface` with no edge (design/DECISION.md, Surfaces).
    func flatCard() -> some View {
        padding(Theme.Space.m)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: Theme.Radius.l, style: .continuous).fill(Theme.Palette.surface))
    }
}
