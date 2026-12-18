import SwiftUI

// The player bar's strips and its quick shift (plans/player-bar.md section 5; design/exploration/player-controls/
// round3.html, variant 1 "Toolbar strip"). tvOS builds the chips and the Style row (the subtitle menu draws them there
// too); the strips and the quick shift are not built there.

private var bar: StreamChoiceWords.Player.Bar { StreamChoice.words.player.bar }

/// The 16 percent white of the bar's pills and chips; a checked chip takes the selected fill and a light inner edge.
private let pillFill = Color.white.opacity(0.16)

/// A strip's chip: a pill of text (and a mark), at least a target tall; `checked` marks the one on.
struct StripChip<Mark: View>: View {
    let title: String
    var checked = false
    var ghost = false
    /// A choice among others (a radio): `checked` is said as selected. Style is an opener, whose state is its own.
    var choice = true
    @ViewBuilder var mark: Mark
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                mark
                Text(title).textFont(Theme.type.callout, weight: .semibold, relativeTo: .callout).lineLimit(1).fixedSize()
            }
            .padding(.horizontal, 14)
            .frame(minWidth: Theme.minTarget, minHeight: Theme.minTarget)
            .background {
                Capsule().fill(checked ? Theme.Palette.selectedFill : ghost ? .clear : pillFill)
                if checked { Capsule().strokeBorder(.white.opacity(0.7), lineWidth: 2) }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(FocusPlainStyle(shape: Capsule()))
        .accessibilityAddTraits(choice && checked ? .isSelected : [])
    }
}

extension StripChip where Mark == EmptyView {
    init(title: String, checked: Bool = false, ghost: Bool = false, action: @escaping () -> Void) {
        self.init(title: title, checked: checked, ghost: ghost, choice: true, mark: { EmptyView() }, action: action)
    }
}

/// A strip's label ("Subtitles", "Audio") and the thin line between its parts.
@MainActor private func stripLabel(_ glyph: String, _ title: String) -> some View {
    HStack(spacing: 8) {
        Glyph(glyph, size: 18)
        Text(title).textFont(Theme.type.callout, weight: .semibold, relativeTo: .callout).fixedSize()
    }
    .foregroundStyle(Theme.Palette.muted)
    .padding(.horizontal, 6)
    .accessibilityHidden(true)
}

@MainActor private var divider: some View {
    Rectangle().fill(.white.opacity(0.24)).frame(width: 1, height: 26).accessibilityHidden(true)
}

#if !os(tvOS)

/// One strip row: its parts in glass, one line while they fit, wrapping onto more lines when the bar is narrower than
/// them, as the web's strips do: every chip and group stays in sight and in reach, `pinned` (Style, Close) last. A
/// row that scrolled had More languages cut under Style and Shadow past the edge on an iPhone (QA r5, R5-28).
private struct StripRow<Content: View, Pinned: View>: View {
    @ViewBuilder let content: Content
    @ViewBuilder var pinned: Pinned

    var body: some View {
        FlowRow(spacing: 8, middle: true) {
            content
            pinned
        }
        .padding(6)
        // A capsule on one line (44 and 6 around it), its corners kept on more.
        .glass(RoundedRectangle(cornerRadius: 28, style: .continuous), strong: true)
    }
}

extension StripRow where Pinned == EmptyView {
    init(@ViewBuilder content: () -> Content) {
        self.content = content()
        self.pinned = EmptyView()
    }
}

/// The quick shift (D2, D11, D12): Earlier, the value and Later in one capsule beside Subtitles. A tap moves 0.25 s; a
/// hold repeats by `HoldRule.quick`; the value resets to its rest (the track's automatic timing, else 0). On the Mac
/// each part takes the keyboard with Full Keyboard Access (Space and Return held); VoiceOver adjusts the value. `chevrons`: Earlier and Later as arrows
/// (D16 b, D17 a), their names unchanged.
struct QuickShift: View {
    let value: Double
    /// The line sits at its rest: a press on the value does nothing.
    let atRest: Bool
    /// The track the value is for: a new one ends a hold under way.
    let track: String
    var chevrons = false
    /// Its words' size before Dynamic Type (the iPhone's is smaller), as `BarFit` measures them.
    var textSize = Theme.type.callout
    /// A step by the signed amount; `spoken` false for VoiceOver's own adjust, which it reads itself.
    let move: (Double, _ spoken: Bool) -> Void
    /// Back to the rest, sent at once.
    let reset: () -> Void
    /// Pressed or let go: the controls stay up while a hold runs, and their timer starts again after it.
    var holding: (Bool) -> Void = { _ in }
    @State private var hold: TimingHold?
    @State private var pressing = 0
    @GestureState private var touchingEarlier = false
    @GestureState private var touchingLater = false
    @FocusState private var focus: Int?
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        HStack(spacing: 0) {
            side(-1)
            valueView
            side(1)
        }
        .background(Capsule().fill(pillFill))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(bar.names.timing)
        .onAppear { hold = TimingHold(rule: .quick) { move($0, true) } }
        .onDisappear { stop(single: false) }
        .onChange(of: track) { stop(single: false) }
        .onChange(of: scenePhase) { _, phase in if phase != .active { stop(single: false) } }
        .onChange(of: focus) { old, _ in if old == pressing, pressing != 0 { stop(single: false) } }
        // A touch the system took back (a banner, Control Center) resets the gesture with no end.
        .onChange(of: touchingEarlier) { _, now in if !now { touchEnded(-1) } }
        .onChange(of: touchingLater) { _, now in if !now { touchEnded(1) } }
    }

    private var valueView: some View {
        Text(PlayerLayout.delayText(value))
            .textFont(textSize, weight: .semibold, relativeTo: .callout)
            .monospacedDigit()
            .frame(minWidth: BarFit.shiftValue, minHeight: Theme.minTarget)
            .contentShape(Capsule())
            .onTapGesture(perform: resetIfAway)
            .focusable(interactions: .activate)
            .focusEffectDisabled()
            .focused($focus, equals: 0)
            .modifier(FocusRing(shape: Capsule(), active: focus == 0))
            .onKeyPress(keys: [.space, .return], phases: .down) { press in
                guard PlayerLayout.stepperKey(press.modifiers) else { return .ignored }
                resetIfAway()
                return .handled
            }
            .accessibilityElement()
            .accessibilityLabel(PlayerLayout.shiftValueName(value, atRest: atRest))
            .accessibilityAddTraits(.isButton)
            .accessibilityAction(.default, resetIfAway)
            .accessibilityAdjustableAction { direction in
                move(direction == .increment ? PlayerLayout.quickStep : -PlayerLayout.quickStep, false)
            }
    }

    /// Nothing happens at the rest.
    private func resetIfAway() {
        guard !atRest else { return }
        reset()
    }

    /// Earlier (-1) or Later (1): a press and hold by the shift's rule, not the system's repeat.
    private func side(_ direction: Int) -> some View {
        Group {
            if chevrons {
                Glyph(direction < 0 ? "chevron-left" : "chevron-right", size: 18)
            } else {
                Text(direction < 0 ? bar.earlier : bar.later)
                    .textFont(textSize, weight: .semibold, relativeTo: .callout)
                    .fixedSize()
                    .padding(.horizontal, BarFit.shiftPad)
            }
        }
        .frame(minWidth: Theme.minTarget, minHeight: Theme.minTarget)
        .background(Capsule().fill(.white.opacity(pressing == direction ? 0.16 : 0)))
        .contentShape(Capsule())
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating(direction < 0 ? $touchingEarlier : $touchingLater) { _, state, _ in state = true }
                .onChanged { _ in if pressing != direction { start(direction) } }
                .onEnded { _ in if pressing == direction { stop(single: true) } }
        )
        .focusable(interactions: .activate)
        .focusEffectDisabled()
        .focused($focus, equals: direction)
        .modifier(FocusRing(shape: Capsule(), active: focus == direction))
        .onKeyPress(keys: [.space, .return], phases: [.down, .repeat, .up]) { press in
            guard PlayerLayout.stepperTakes(down: press.phase == .down, modifiers: press.modifiers) else { return .ignored }
            switch press.phase {
            case .down: start(direction)
            case .up: if pressing == direction { stop(single: true) }
            default: break
            }
            return .handled
        }
        .accessibilityElement()
        .accessibilityLabel(direction < 0 ? bar.names.earlier : bar.names.later)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { move(Double(direction) * PlayerLayout.quickStep, true) }
    }

    private func start(_ direction: Int) {
        pressing = direction
        holding(true)
        hold?.start(direction)
    }

    private func touchEnded(_ direction: Int) {
        Task { @MainActor in if pressing == direction { stop(single: false) } }
    }

    private func stop(single: Bool) {
        let was = pressing
        pressing = 0
        hold?.stop(single: single)
        if was != 0 { holding(false) }
    }
}

#endif

/// The subtitle menu's Style row (plans/player-bar.md D6, D7; plans/2026-12-18-subtitle-menu-versions-panel.md 2.1.5):
/// Size and Position, each written to the profile on its press. The look itself is Settings' Subtitle look.
struct SubtitleStyleRow: View {
    let model: PlayerModel
    /// An upright phone: Position does nothing there (D7) and says so.
    let upright: Bool

    var body: some View {
        FlowRow(spacing: 8, middle: true) {
            let size = model.subtitleSize
            stepper(bar.size, value: BarRules.sizeText(size), down: ("minus", bar.names.smaller), up: ("plus", bar.names.larger),
                    lower: BarRules.sizeStep(size, by: -1).map { s in { model.setSubtitleSize(s) } },
                    higher: BarRules.sizeStep(size, by: 1).map { s in { model.setSubtitleSize(s) } })
            divider
            let position = model.subtitlePosition
            stepper(bar.position, value: BarRules.positionText(position), down: ("chevron-down", bar.lower), up: ("chevron-up", bar.higher),
                    lower: BarRules.positionStep(position, by: -1).map { p in { model.setSubtitlePosition(p) } },
                    higher: BarRules.positionStep(position, by: 1).map { p in { model.setSubtitlePosition(p) } })
            if upright {
                Text(bar.sidewaysOnly).textFont(Theme.type.caption, relativeTo: .caption).foregroundStyle(Theme.Palette.muted).fixedSize()
            }
        }
    }

    /// Size or Position: its name, a step down, its value, a step up; one adjustable element for a reader.
    private func stepper(
        _ name: String, value: String, down: (String, String), up: (String, String), lower: (() -> Void)?, higher: (() -> Void)?
    ) -> some View {
        HStack(spacing: 4) {
            Text(name).textFont(Theme.type.callout, weight: .semibold, relativeTo: .callout).foregroundStyle(Theme.Palette.muted)
                .fixedSize().padding(.trailing, 4)
            stepButton(down, lower)
            Text(value).textFont(Theme.type.callout, weight: .semibold, relativeTo: .callout).monospacedDigit()
                .frame(minWidth: 64).fixedSize()
            stepButton(up, higher)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name)
        .accessibilityValue(value)
        .accessibilityAdjustableAction { direction in (direction == .increment ? higher : lower)?() }
    }

    private func stepButton(_ glyph: (name: String, label: String), _ action: (() -> Void)?) -> some View {
        Button { action?() } label: {
            Glyph(glyph.name, size: 18)
                .frame(width: Theme.minTarget, height: Theme.minTarget)
                .background(Circle().fill(pillFill))
                .contentShape(Circle())
        }
        .buttonStyle(FocusPlainStyle(shape: Circle()))
        .disabled(action == nil)
        .opacity(action == nil ? 0.4 : 1)
        .accessibilityLabel(glyph.label)
    }
}

#if !os(tvOS)
/// The audio strip (section 5): left-aligned over the bar's left end, one chip per track; with one track or none
/// listed, that one and Choose a version.
struct AudioStrip: View {
    let model: PlayerModel
    let chooseVersion: (() -> Void)?
    let close: () -> Void
    @FocusState private var focus: Int?

    var body: some View {
        StripRow {
            stripLabel("audio-lines", bar.names.audio)
            HStack(spacing: 8) {
                ForEach(model.audioTracks.indices, id: \.self) { index in
                    StripChip(title: model.audioTracks[index], checked: model.audioTrack == index) {
                        Glyph("audio-lines", size: 16)
                    } action: { model.selectAudio(index) }
                    .focused($focus, equals: index)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(bar.names.audioTrack)
            if model.audioTracks.count <= 1, let chooseVersion {
                StripChip(title: bar.chooseVersion, ghost: true, mark: { EmptyView() }, action: chooseVersion)
            }
        } pinned: {
            closeButton(close)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(bar.names.audio)
        .onAppear { if KeyboardNavigation.on { focus = model.audioTrack ?? 0 } }
    }
}

@MainActor private func closeButton(_ close: @escaping () -> Void) -> some View {
    Button(action: close) {
        Glyph("x", size: 18).frame(width: Theme.minTarget, height: Theme.minTarget).contentShape(Circle())
    }
    .buttonStyle(FocusPlainStyle(shape: Circle()))
    .accessibilityLabel(bar.close)
}
#endif
