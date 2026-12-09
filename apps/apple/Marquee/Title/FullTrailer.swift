import SwiftUI

#if !os(tvOS)
/// A title's trailer full screen (plans/trailer-inline.md 7): YouTube's own player (the title page's `player`),
/// taking no input, under our controls, so nothing leaves for YouTube. The picture at 16:9, the position bar under
/// it, then the trailer's name with Pause or Play, Sound and Close. Its sound is its own, never the session's. A
/// trailer YouTube will not play here gives way to the next one, then to a quiet line; its end, or the app going to
/// the background, closes it. The Mac: Space pauses and plays, Left and Right seek 10 s, Escape closes.
struct FullTrailer: View {
    let trailers: [Trailer]
    let player: TrailerPlayer
    let close: () -> Void
    @State private var state = TrailerState()
    @State private var index = 0
    @State private var failed = false
    /// How many leading trailers YouTube refused here before this one: said under the bar, never a silent swap.
    @State private var skipped = 0
    /// On at open (the viewer asked for it), except in a walk build, which plays every trailer silent.
    @State private var loud = !TrailerPlayer.walk
    /// Where a drag on the bar will land, until it is let go.
    @State private var held: Double?
    @State private var dragging = false
    /// The wait shows only past 300 ms, so a quick start never flashes it.
    @State private var waiting = false
    /// The controls show on any input; `wakes` restarts their idle timer.
    @State private var awake = true
    @State private var wakes = 0
    /// The picture has played once: from then on it stays.
    @State private var shown = false
    @FocusState private var focus: Control?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(iOS)
    @State private var voiceOver = UIAccessibility.isVoiceOverRunning
    #else
    private let voiceOver = false
    #endif
    @Environment(\.scenePhase) private var scenePhase

    private enum Control: Hashable { case page, toggle, close }
    private static let seekStep: Double = 10
    private static let failedLine = "This trailer can't play here."

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            // The picture edge to edge at 16:9, letterboxed by the black page. It fades in once it plays, so neither a
            // black box nor YouTube's start frame shows.
            ZStack {
                if state.loading { TrailerSurface(player: player).opacity(shown ? 1 : 0) }
                if failed {
                    Text(Self.failedLine)
                        .textFont(Theme.type.callout, relativeTo: .callout)
                        .foregroundStyle(Theme.Palette.muted)
                        .multilineTextAlignment(.center)
                        .padding(24)
                } else if waiting {
                    ProgressView().controlSize(.large).tint(.white).accessibilityLabel("Loading trailer")
                }
            }
            .aspectRatio(16 / 9, contentMode: .fit)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.3), value: shown)
            controls
                .opacity(visible ? 1 : 0)
                .allowsHitTesting(visible)
                .animation(reduceMotion ? nil : .easeInOut(duration: visible ? 0.12 : 0.3), value: visible)
        }
        // A touch or the pointer on the page shows the controls; a tap on a shown bar over the picture hides them.
        .contentShape(Rectangle())
        .onTapGesture { if visible, state.playing, !state.paused { awake = false } else { wake() } }
        #if os(macOS)
        .onContinuousHover { _ in wake() }
        #endif
        .focusable()
        .focusEffectDisabled()
        .focused($focus, equals: .page)
        .defaultFocus($focus, .page)
        // Once a press: a held key never flickers the trailer or runs it to its end.
        .onKeyPress(.space, phases: .down) { _ in
            wake()
            player.toggle()
            return .handled
        }
        .onKeyPress(.leftArrow, phases: .down) { _ in seek(by: -Self.seekStep) }
        .onKeyPress(.rightArrow, phases: .down) { _ in seek(by: Self.seekStep) }
        .accessibilityAddTraits(.isModal)
        #if os(iOS)
        .onReceive(NotificationCenter.default.publisher(for: UIAccessibility.voiceOverStatusDidChangeNotification)) { _ in
            voiceOver = UIAccessibility.isVoiceOverRunning
        }
        #endif
        .task(id: index) { start() }
        .task(id: TrailerWait(buffering: state.buffering, failed: failed)) {
            waiting = false
            guard state.buffering, !failed else { return }
            try? await Task.sleep(for: .milliseconds(300))
            if !Task.isCancelled { waiting = true }
        }
        // The controls go after a few idle seconds of a playing trailer; paused, waiting and failed keep them, and so
        // does VoiceOver, which finds them where they are.
        .task(id: Idle(wakes: wakes, paused: state.paused, buffering: state.buffering, failed: failed)) {
            awake = true
            guard !state.paused, !state.buffering, !failed else { return }
            try? await Task.sleep(for: .seconds(3))
            if !Task.isCancelled { awake = false }
        }
        .onChange(of: state.playing) { _, now in if now, !state.buffering { shown = true } }
        .onChange(of: state.buffering) { _, now in if !now { shown = true } }
        .onChange(of: index) { _, _ in shown = false }
        .onChange(of: waiting) { _, now in
            if now, !failed { AccessibilityNotification.Announcement("Loading trailer").post() }
        }
        .onChange(of: failed) { _, now in
            guard now else { return }
            focus = .close
            AccessibilityNotification.Announcement(Self.failedLine).post()
        }
        .onChange(of: scenePhase) { _, phase in if phase == .background { close() } }
        .onDisappear { player.stop() }
    }

    private var visible: Bool { awake || voiceOver }

    private func wake() {
        wakes += 1
    }

    /// The top (Close, the name) and the bottom (Play, the bar, Sound) over the picture, each on a scrim.
    private var controls: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Button(action: close) { Label("Close", glyph: "x") }
                    .buttonStyle(TrailerRoundStyle())
                    .focused($focus, equals: .close)
                    .keyboardShortcut(.cancelAction)
                Text(trailers[safe: index]?.title ?? "")
                    .textFont(Theme.type.headline, weight: .bold, relativeTo: .headline)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .padding(.bottom, 40)
            .background(LinearGradient(colors: [.black.opacity(0.72), .clear], startPoint: .top, endPoint: .bottom))
            Spacer(minLength: 0)
            VStack(alignment: .leading, spacing: 8) {
                if !failed, let line = trailerSkippedLine(skipped) {
                    Text(line)
                        .textFont(Theme.type.callout, relativeTo: .callout)
                        .foregroundStyle(Theme.Palette.muted)
                }
                HStack(spacing: 12) {
                    Button(action: player.toggle) {
                        Label(state.paused ? "Play" : "Pause", glyph: state.paused ? "play-fill" : "pause-fill")
                    }
                    .buttonStyle(TrailerRoundStyle(main: true))
                    .disabled(failed)
                    .focused($focus, equals: .toggle)
                    bar
                    Button {
                        loud.toggle()
                        player.loud(loud)
                    } label: {
                        Label("Sound", glyph: loud ? "volume-2" : "volume-x")
                    }
                    .buttonStyle(TrailerRoundStyle(on: loud))
                    .disabled(failed)
                    .accessibilityAddTraits(.isToggle)
                    .accessibilityValue(loud ? "On" : "Off")
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 56)
            .padding(.bottom, 12)
            .background(LinearGradient(colors: [.clear, .black.opacity(0.78)], startPoint: .top, endPoint: .bottom))
        }
    }

    /// Elapsed, the bar, remaining: the film player's Slider, named "Position".
    private var bar: some View {
        let position = held ?? state.seconds
        return HStack(spacing: 12) {
            Text(timecode(position)).monospacedDigit().accessibilityHidden(true)
            // A drag previews and seeks once let go; VoiceOver's adjust and the arrow keys seek at once.
            Slider(
                value: Binding(get: { held ?? state.seconds }, set: { value in
                    let move = trailerSliderMove(value, dragging: dragging)
                    held = move.held
                    if let to = move.seek { seek(to: to) }
                }),
                in: 0...max(1, state.length - 2)
            ) { editing in
                dragging = editing
                guard !editing, let to = held else { return }
                held = nil
                seek(to: to)
            }
            .disabled(failed || state.length <= 0)
            .accessibilityLabel("Position")
            .accessibilityValue("\(timecode(position)) of \(timecode(state.length))")
            Text("-" + timecode(max(0, state.length - position))).monospacedDigit().accessibilityHidden(true)
        }
        .textFont(Theme.type.callout, relativeTo: .callout)
        .foregroundStyle(Color.white.opacity(0.78))
    }

    private func start() {
        guard let trailer = trailers[safe: index] else {
            failed = true
            return
        }
        failed = false
        // One player at a time: Home's lets go first.
        TrailerPlayer.shared.release()
        player.play(trailer.youtubeId, into: state, cap: 0, full: true, loud: loud) { why in
            // Refused (embedding off, gone): the next trailer, then the line. Never ready (YouTube unreachable): the
            // line at once, not another 15 s per trailer.
            if why != "error", why != "timeout", why != "lost" {
                close()
            } else if why == "error", index + 1 < trailers.count {
                skipped = index + 1
                index += 1
            } else {
                failed = true
            }
        }
    }

    private func seek(by: Double) -> KeyPress.Result {
        guard state.length > 0 else { return .ignored }
        seek(to: state.seconds + by)
        return .handled
    }

    private func seek(to: Double) {
        let to = trailerSeekTarget(to, state.length, by: 0)
        state.seconds = to
        player.seek(to)
    }

    private func timecode(_ seconds: Double) -> String {
        clock(ms: Int64(max(0, seconds.isFinite ? seconds : 0) * 1000))
    }
}

private struct Idle: Equatable {
    let wakes: Int
    let paused: Bool
    let buffering: Bool
    let failed: Bool
}

/// The film player's round transport: the secondary's fill in a circle with a white glyph, 44 pt, 56 pt for Play.
private struct TrailerRoundStyle: ButtonStyle {
    var main = false
    var on = false

    func makeBody(configuration: Configuration) -> some View {
        Round(configuration: configuration, main: main, on: on)
    }

    private struct Round: View {
        let configuration: ButtonStyleConfiguration
        let main: Bool
        let on: Bool
        @KeyboardFocused private var focused
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            let size: CGFloat = main ? 56 : 44
            configuration.label
                .labelStyle(.iconOnly)
                .foregroundStyle(.white)
                .frame(width: size, height: size)
                .background(SecondaryFill(shape: Circle(), on: on || main))
                .pressVeil(Circle(), pressed: configuration.isPressed)
                .modifier(FocusRing(shape: Circle(), active: focused))
                .contentShape(Circle())
                .opacity(enabled ? 1 : 0.4)
        }
    }
}

private struct TrailerWait: Equatable {
    let buffering: Bool
    let failed: Bool
}
#endif
