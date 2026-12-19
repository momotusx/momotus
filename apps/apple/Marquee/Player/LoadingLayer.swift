import SwiftUI

/// The loading layer until a start's first frame (plans/player-polish.md 1.2, design/DECISION.md "Loading"): the
/// title's backdrop at 30 percent with a light blur over the page color; the title's logo, trimmed to its drawn box
/// (ArtLoader crops the transparent margins as it decodes), large and centered as a faint copy with the solid copy
/// revealed from the left by the core's start progress, its edge feathered; with no logo the name in display type
/// filled the same way; under it the player's words and the core's stage line, then `action` (Choose another
/// version). Back at the top left off the TV; on the TV nothing takes focus by itself and the remote's Back cancels.
/// A gentle pulse, none under reduced motion. A mid-play stall keeps the spinner instead.
struct LoadingLayer<Action: View>: View {
    /// The title's name, or "Zap" while a zap hides it.
    let name: String
    let art: LoadingArt
    /// The core's start progress (`start.progress`), 0 to 1; nil before the first source and from `ready` on.
    let progress: Double?
    let ready: Bool
    let lines: [String]
    /// Leaves the player; nil on the TV, whose remote has Back.
    let back: (() -> Void)?
    @ViewBuilder let action: Action

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.metrics) private var metrics
    @State private var fill = 0.0
    @State private var logoArt: DecodedArt?
    @State private var logoDone = false
    @State private var backdropArt: DecodedArt?

    var body: some View {
        // The reader takes the safe area it is given; the layer's parts reach past it themselves.
        GeometryReader { geo in
            let safe = geo.safeAreaInsets
            // The whole window, safe areas included: the mark sizes from it.
            let full = CGSize(width: geo.size.width + safe.leading + safe.trailing, height: geo.size.height + safe.top + safe.bottom)
            ZStack {
                Theme.Palette.bg.ignoresSafeArea().allowsHitTesting(false)
                backdrop
                head(full)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .ignoresSafeArea()
                #if !os(tvOS)
                if let back { backButton(back, safe: safe) }
                #endif
            }
        }
        .onChange(of: [progress ?? -1, ready ? 1 : 0], initial: true) {
            let next = LoadingRules.fill(after: fill, progress: progress, ready: ready)
            guard next != fill else { return }
            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.9)) { fill = next }
        }
        .task(id: art.logo) { await loadLogo() }
        .task(id: art.backdrop) {
            backdropArt = nil
            let start = ContinuousClock.now
            let loaded = await ArtLoader.shared.image(art.backdrop, maxPixels: ArtSize.backdrop)
            guard !Task.isCancelled else { return }
            withAnimation(reveal(since: start)) { backdropArt = loaded }
        }
    }

    /// The backdrop dimmed and blurred, its soft edge kept off screen; an overlay, so its size never reaches layout.
    private var backdrop: some View {
        Color.clear
            .overlay {
                if let backdropArt {
                    Image(decorative: backdropArt.image, scale: 1)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .blur(radius: LoadingRules.tv ? 12 : 8)
                        .scaleEffect(1.06)
                        .opacity(LoadingRules.backdropOpacity)
                        .transition(.opacity)
                }
            }
            .clipped()
            .ignoresSafeArea()
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    /// The mark, the words under it and the action, centered.
    private func head(_ full: CGSize) -> some View {
        let phone = LoadingRules.phone
        return VStack(spacing: phone ? 16 : LoadingRules.tv ? 40 : 24) {
            mark(phone: phone, full: full)
                .modifier(Pulse(on: !reduceMotion))
            VStack(spacing: 4) {
                ForEach(lines, id: \.self) { Text($0) }
            }
            .textFont(Theme.type.callout, relativeTo: .callout)
            .foregroundStyle(.white.opacity(0.8))
            .multilineTextAlignment(.center)
            .allowsHitTesting(false)
            action
        }
        .padding(.horizontal, Theme.Space.l)
    }

    /// The logo or the name, filled to the core's progress; one element that says what loads.
    private func mark(phone: Bool, full: CGSize) -> some View {
        Group {
            switch LoadingRules.mark(known: art.known, logo: art.logo, loaded: logoArt != nil, done: logoDone) {
            case .logo:
                if let image = logoArt?.image {
                    let ratio = CGFloat(image.width) / CGFloat(max(image.height, 1))
                    let width = LoadingRules.markWidth(ratio: ratio, in: full, phone: phone, deck: false)
                    Filled(fill: fill) {
                        Image(decorative: image, scale: 1).resizable().aspectRatio(contentMode: .fit)
                    }
                    .frame(width: width, height: width / ratio)
                }
            case .name:
                let type = LoadingRules.name(in: full, phone: phone, deck: false)
                Filled(fill: fill) {
                    Text(name)
                        .display(type.points)
                        .foregroundStyle(.white)
                        .multilineTextAlignment(.center)
                        .lineLimit(3)
                        .minimumScaleFactor(0.5)
                }
                .frame(maxWidth: type.width)
            case .waiting:
                Color.clear.frame(width: 1, height: 1)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Loading \(name)")
    }

    #if !os(tvOS)
    /// Where the controls' Back sits once the picture shows, so it never moves at the first frame.
    private func backButton(_ back: @escaping () -> Void, safe: EdgeInsets) -> some View {
        let phone = LoadingRules.phone
        return Button(action: back) {
            Glyph("chevron-left", size: 22)
                .frame(width: 40, height: 40)
                .glass(Circle())
                // A 44 pt target around the 40 pt circle.
                .frame(width: Theme.minTarget, height: Theme.minTarget)
        }
        .buttonStyle(.round)
        .accessibilityLabel("Back")
        .padding(.leading, phone ? PhoneFrame.side(safe: safe.leading) : metrics.gutter)
        .padding(.top, phone ? PhoneFrame.topGap : metrics.wide ? Theme.Space.m : Theme.Space.s)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
    #endif

    /// The logo at the decoded size the title page asks for, so a title opened from its page draws it at once.
    private func loadLogo() async {
        guard let logo = art.logo else {
            logoArt = nil
            logoDone = true
            return
        }
        if let url = URL(string: logo), let hit = ArtLoader.shared.cached(url, maxPixels: ArtSize.logo) {
            logoArt = hit
            logoDone = true
            return
        }
        logoArt = nil
        logoDone = false
        let loaded = await ArtLoader.shared.image(logo, maxPixels: ArtSize.logo)
        guard !Task.isCancelled else { return }
        logoArt = loaded
        logoDone = true
    }
}

/// The faint copy of `content` and over it the solid copy revealed from the left to `fill`, its edge feathered.
private struct Filled<Content: View>: View {
    let fill: Double
    @ViewBuilder let content: Content

    var body: some View {
        ZStack {
            content.opacity(LoadingRules.faint)
            content.mask { Reveal(fill: fill) }
        }
    }
}

/// The solid copy's mask: opaque up to the edge, then a feather 6 percent of the mark wide; it slides as the fill
/// eases, so the edge moves smoothly.
private struct Reveal: View {
    let fill: Double

    var body: some View {
        GeometryReader { geo in
            let width = geo.size.width
            HStack(spacing: 0) {
                Rectangle().frame(width: width)
                LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
                    .frame(width: width * LoadingRules.feather)
            }
            .offset(x: (LoadingRules.revealEdge(fill).from - 1) * width)
        }
    }
}

/// A slow breath of the mark while it waits: opacity and a small scale, two seconds each way.
private struct Pulse: ViewModifier {
    let on: Bool

    func body(content: Content) -> some View {
        if on {
            content.phaseAnimator([false, true]) { view, out in
                view.opacity(out ? 0.85 : 1).scaleEffect(out ? 1.03 : 1)
            } animation: { _ in .easeInOut(duration: 2) }
        } else {
            content
        }
    }
}
