import SwiftUI

/// The versions panel over the paused player (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3, design round 3
/// B11), from the Versions pill, the audio strip's Choose a version and the failure card's choose another: a glass
/// panel at the right with the film in sight beside it. The quality filters on top, each with its count; a column
/// head, then one line per version that never wraps; the size filter's foot under them. It opens on the playing
/// version's quality, its row under the keys; a row plays and closes, Back or Esc closes.
struct VersionsPanel: View {
    let model: VersionsModel
    let heading: String
    /// The version playing: its row is tinted and says Playing, and the panel opens on it.
    let playingKey: String?
    /// The profile's size cap (`streams.hideOverBytes`), which the foot names while larger versions are listed.
    let cap: Int64?
    let choose: (String) -> Void
    let close: () -> Void
    /// The device's form; a shot draws the others from the Mac.
    var form: VersionsPanelRules.Form = VersionsPanel.deviceForm
    /// The window, for an upright phone's sheet.
    @State private var window: CGSize = .zero
    /// nil until the list first holds versions: then the playing one's section, else All.
    @State private var filter: VersionsPanelRules.Filter?
    /// The sections' keys as first shown, held while the panel is open, so a row never moves under the keys.
    @State private var held: [String: [String]] = [:]
    @FocusState private var focus: VersionsPanelRules.Stop?
    /// The keyboard's stop on the Mac, where a plain button takes no focus without Full Keyboard Access: the panel
    /// holds the focus and moves this highlight (it mirrors `focus` elsewhere).
    @State private var current: VersionsPanelRules.Stop?
    @FocusState private var panelFocused: Bool
    /// The rows' width inside the panel's padding, for the columns.
    @State private var inner: CGFloat = 0
    @Environment(\.metrics) private var metrics

    private typealias Rules = VersionsPanelRules
    private var words: StreamChoiceWords { StreamChoice.words }
    private var snapshot: VersionsSnapshot? { model.snapshot }
    private var all: [VersionRow] { Rules.rows(snapshot, held: held) }
    private var selected: Rules.Filter { filter ?? .all }
    private var chips: [Rules.Chip] { Rules.filters(all, in: snapshot) }
    private var shown: [VersionRow] { Rules.rows(selected, all, in: snapshot) }
    private var selectedIndex: Int { chips.firstIndex { $0.filter == selected } ?? 0 }
    private var foot: Rules.Foot? { Rules.foot(snapshot, cap: cap) }
    /// The filter on emptied by the size filter: why, with the one Show them.
    private var emptied: String? { Rules.emptied(selected, shown: shown.count, snapshot) }
    private var showAt: Rules.ShowAt? { Rules.showAt(emptied: emptied, foot: foot) }

    static var deviceForm: VersionsPanelRules.Form {
        #if os(tvOS)
        .tv
        #elseif os(iOS)
        UIDevice.current.userInterfaceIdiom == .phone ? .phone : .wide
        #else
        .wide
        #endif
    }

    private var gap: CGFloat { form == .phone ? 8 : 18 }
    private var sheet: Bool { Rules.sheet(window: window, form: form) }

    var body: some View {
        GeometryReader { geo in
            let sheet = Rules.sheet(window: geo.size, form: form)
            (sheet ? AnyLayout(VStackLayout(spacing: 0)) : AnyLayout(HStackLayout(spacing: 0))) {
                // The film stays in sight; a click or tap on it goes back to it.
                Color.black.opacity(0.35)
                    .ignoresSafeArea()
                    .contentShape(Rectangle())
                    .onTapGesture(perform: close)
                    .accessibilityHidden(true)
                panel
                    .frame(width: sheet ? nil : Rules.width(window: geo.size, form: form),
                           height: sheet ? geo.size.height * Rules.sheetShare : nil)
                    .background { Color.clear.glass(Rectangle(), strong: true).ignoresSafeArea() }
            }
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { window = $0 }
        .foregroundStyle(Theme.Palette.text)
        #if os(macOS)
        // The panel takes the keys, so the arrows and Return are its own, never the player's under it.
        .focusable(interactions: .edit)
        .focusEffectDisabled()
        .focused($panelFocused)
        .onKeyPress(.upArrow) { key(.up) }
        .onKeyPress(.downArrow) { key(.down) }
        .onKeyPress(.leftArrow) { key(.left) }
        .onKeyPress(.rightArrow) { key(.right) }
        .onKeyPress(.return) { press() }
        #endif
        .onAppear {
            model.freeze()
            #if os(macOS)
            panelFocused = true
            #endif
        }
        .onChange(of: snapshot?.sections, initial: true) { _, sections in held = VersionWords.hold(sections, shown: held) }
        .onChange(of: all.map(\.key), initial: true) { _, keys in
            guard filter == nil, !keys.isEmpty else { return }
            let opening = Rules.opening(all, playing: playingKey, in: snapshot)
            filter = opening
            let index = chips.firstIndex { $0.filter == opening } ?? 0
            setStop(Rules.landing(Rules.rows(opening, all, in: snapshot), playing: playingKey, filter: index))
        }
    }

    private var panel: some View {
        VStack(alignment: .leading, spacing: 0) {
            header.padding(.bottom, gap)
            filterRow.padding(.bottom, gap)
            if !sheet { columnHead }
            ScrollViewReader { proxy in
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        if let line = emptied {
                            emptiedLine(line)
                        } else if let empty = snapshot?.empty, let line = VersionWords.emptyLine(empty.kind) {
                            Text(line).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted)
                                .padding(.vertical, 10)
                        }
                        ForEach(Array(shown.enumerated()), id: \.element.key) { index, row in
                            rowView(row, index: index)
                        }
                    }
                    .padding(.vertical, 4)
                }
                .scrollIndicators(.hidden)
                .onChange(of: current) { _, stop in if let stop, case .row = stop { withAnimation(Theme.Motion.focus) { proxy.scrollTo(stop) } } }
            }
            if let foot { footBar(foot) }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { inner = $0 }
        .padding(.top, form == .phone ? 12 : Theme.Space.l)
        .padding(.leading, form == .phone ? 18 : Theme.Space.l)
        .padding(.trailing, form == .phone ? 18 : metrics.gutter)
    }

    // MARK: the parts

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(words.player.bar.names.versions)
                .display(form == .phone ? Theme.type.headline : Theme.type.title2)
                .accessibilityAddTraits(.isHeader)
            Text(heading)
                .textFont(Theme.type.callout, relativeTo: .callout)
                .foregroundStyle(Theme.Palette.muted)
                .lineLimit(1)
            if let status = VersionWords.status(snapshot) {
                Text(status).textFont(Theme.type.caption, relativeTo: .caption).foregroundStyle(Theme.Palette.muted).lineLimit(1)
            }
            Spacer(minLength: 8)
            #if !os(tvOS)
            // The remote's Back closes it on TV (the player's exit command); Esc here.
            Button(action: close) {
                Glyph("x", size: 18).frame(width: Theme.minTarget, height: Theme.minTarget).contentShape(Circle())
            }
            .buttonStyle(FocusPlainStyle(shape: Circle()))
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel(words.player.bar.close)
            #endif
        }
    }

    /// All, the qualities, a divider, Direct links: one choice at a time, each with its count; OK or a click switches.
    @ViewBuilder private var filterRow: some View {
        // A sheet wraps them, every one whole; elsewhere the row scrolls sideways where they outgrow the panel.
        if sheet {
            FlowRow(spacing: 8, middle: true) { chipButtons }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(words.kind.label)
        } else {
            ScrollView(.horizontal) {
                HStack(spacing: 8) { chipButtons }
                    .padding(4)
            }
            .scrollIndicators(.hidden)
            .scrollClipDisabled()
            .accessibilityElement(children: .contain)
            .accessibilityLabel(words.kind.label)
            #if os(tvOS)
            .focusSection()
            #endif
        }
    }

    private var chipButtons: some View {
                ForEach(Array(chips.enumerated()), id: \.element.filter) { index, chip in
                    // The rule before Direct links would end or start a wrapped line, so a sheet has none.
                    if chip.filter == .direct, !sheet {
                        Rectangle().fill(Theme.Palette.lineStrong).frame(width: 1, height: 24).accessibilityHidden(true)
                    }
                    Button { pick(chip.filter) } label: {
                        HStack(spacing: 6) {
                            Text(chip.label)
                            Text(StreamChoice.grouped(chip.count)).fontWeight(.regular).monospacedDigit()
                        }
                    }
                    .buttonStyle(ChipStyle(selected: chip.filter == selected))
                    // Nothing there and nothing hidden: dimmed, and the focus passes it by.
                    .disabled(chip.dimmed)
                    .opacity(chip.dimmed ? 0.4 : 1)
                    .overlay { if keyLit(.filter(index)) { keyRing(Capsule()) } }
                    .focused($focus, equals: .filter(index))
                    .accessibilityLabel(chip.spoken)
                    .accessibilityAddTraits(chip.filter == selected ? .isSelected : [])
                }
    }

    /// The columns' widths: picture and sound, shared by, size and Playing fixed shares of the row; Starts the rest.
    /// A sheet's are fixed and the badges take the rest.
    private var columns: (features: CGFloat, sharedBy: CGFloat, size: CGFloat, playing: CGFloat) {
        let width = max(inner - 2 * rowPad - 4 * gap, 0)
        if sheet {
            let c = Rules.sheetColumns
            return (max(width - c.sharedBy - c.starts - c.size - c.playing, 0), c.sharedBy, c.size, c.playing)
        }
        return (width * 0.27, width * 0.15, width * 0.13, width * 0.16)
    }

    private var rowPad: CGFloat { form == .phone ? 8 : 14 }

    private var columnHead: some View {
        let c = columns
        let w = words.page.columns
        return HStack(spacing: gap) {
            Text(w["features"] ?? "").frame(width: c.features, alignment: .leading)
            Text(w["sharedBy"] ?? "").frame(width: c.sharedBy, alignment: .trailing)
            Text(w["starts"] ?? "").frame(maxWidth: .infinity, alignment: .leading)
            Text(w["size"] ?? "").frame(width: c.size, alignment: .trailing)
            Color.clear.frame(width: c.playing, height: 1)
        }
        .lineLimit(1)
        .textFont(Theme.type.caption, weight: .semibold, relativeTo: .caption)
        .foregroundStyle(Theme.Palette.dim)
        .padding(.horizontal, rowPad)
        .padding(.bottom, 6)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.Palette.lineStrong).frame(height: 1) }
        .accessibilityHidden(true)
    }

    /// One version in its columns, never wrapping: the badges clip last, the whole line is said.
    private func rowView(_ row: VersionRow, index: Int) -> some View {
        let c = columns
        let playing = row.key == playingKey
        let starts = Rules.starts(row)
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.s, style: .continuous)
        return Button { choose(row.key) } label: {
            HStack(spacing: gap) {
                badgesThatFit(VersionWords.badges(row))
                    .frame(width: c.features, alignment: .leading)
                    .clipped()
                Text(Rules.sharedBy(row).cell).monospacedDigit()
                    .foregroundStyle(row.status.isTorrent ? Theme.Palette.text : Theme.Palette.muted)
                    .frame(width: c.sharedBy, alignment: .trailing)
                HStack(spacing: 6) {
                    if let starts {
                        Glyph(starts.tone.glyph, size: 16).foregroundStyle(starts.tone.color)
                        Text(starts.text).foregroundStyle(Theme.Palette.muted)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Text(row.sizeBytes.map(StreamChoice.bytes) ?? "").fontWeight(.semibold).monospacedDigit()
                    .frame(width: c.size, alignment: .trailing)
                HStack(spacing: 4) {
                    if playing {
                        Glyph("check", size: 16)
                        // A sheet leaves it its check alone; the tint and the spoken label say the rest.
                        if !sheet { Text(words.page.playing).fontWeight(.semibold) }
                    }
                }
                .frame(width: c.playing, alignment: .trailing)
            }
            .lineLimit(1)
            .textFont(Theme.type.callout, relativeTo: .callout)
            .padding(.horizontal, rowPad)
            .frame(minHeight: form == .tv ? 62 : Theme.minTarget)
            .contentShape(shape)
            .background(shape.fill(.white.opacity(lit(.row(index)) ? 0.16 : playing ? 0.1 : 0)))
        }
        .buttonStyle(FocusPlainStyle(shape: shape))
        .focused($focus, equals: .row(index))
        .id(Rules.Stop.row(index))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Rules.spoken(row, playing: playing))
        .accessibilityAddTraits(playing ? .isSelected : [])
        .accessibilityHint(VersionAct.play.hint)
    }

    /// The badges that fit whole, Best pick dropped first, the quality last; the row's spoken label says them all.
    private func badgesThatFit(_ badges: [VersionWords.Badge]) -> some View {
        ViewThatFits(in: .horizontal) {
            ForEach(Array(Rules.badgeChoices(badges).enumerated()), id: \.offset) { _, choice in
                BadgeRow(badges: choice).fixedSize()
            }
        }
    }

    /// A quality the size filter emptied: why, and Show them.
    private func emptiedLine(_ line: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(line).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted)
                .fixedSize(horizontal: false, vertical: true)
            largerButton(lists: true)
        }
        .padding(.vertical, 12)
        .padding(.horizontal, rowPad)
    }

    /// The size filter's foot: how many it left out and over what size, and Show them; Hide them while they are listed.
    private func footBar(_ foot: Rules.Foot) -> some View {
        HStack(spacing: 12) {
            Glyph(foot.lists ? "eye-off" : "eye", size: 18).foregroundStyle(Theme.Palette.muted).accessibilityHidden(true)
            Text(foot.line).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted).lineLimit(2)
            Spacer(minLength: 8)
            if showAt == .foot { largerButton(lists: foot.lists) }
        }
        .padding(.vertical, form == .phone ? 8 : 16)
        .overlay(alignment: .top) { Rectangle().fill(Theme.Palette.line).frame(height: 1) }
        .accessibilityElement(children: .contain)
    }

    /// Show them (`showLarger`), or Hide them (`showLarger(false)`) while they are listed.
    private func largerButton(lists: Bool) -> some View {
        Button(lists ? words.page.larger.show : words.page.larger.hide) { model.showLarger(lists) }
            .buttonStyle(ChipStyle(selected: false))
            .overlay { if keyLit(.show) { keyRing(Capsule()) } }
            .focused($focus, equals: .show)
    }

    /// The Mac's keyboard highlight on a filter or Show them, where the system focus is not drawn.
    private func keyRing<S: InsettableShape>(_ shape: S) -> some View {
        shape.strokeBorder(Theme.Palette.key, lineWidth: Theme.Focus.ring).allowsHitTesting(false)
    }

    // MARK: the actions

    private func pick(_ filter: Rules.Filter) {
        self.filter = filter
        current = chips.firstIndex { $0.filter == filter }.map(Rules.Stop.filter)
    }

    private func setStop(_ stop: Rules.Stop) {
        current = stop
        focus = stop
        #if os(tvOS)
        // As the panel opens its rows are not laid out yet: the focus lands once they are.
        Task { @MainActor in focus = stop }
        #elseif os(macOS)
        // The panel keeps the keys once the stop is laid out, as the track picker does.
        Task { @MainActor in panelFocused = true }
        #endif
    }

    /// A row under the keys: the system focus, and on the Mac the panel's own highlight.
    private func lit(_ stop: Rules.Stop) -> Bool { focus == stop || keyLit(stop) }

    /// The Mac's highlight where the system draws no focus.
    private func keyLit(_ stop: Rules.Stop) -> Bool {
        #if os(macOS)
        current == stop && focus == nil
        #else
        false
        #endif
    }

    #if os(macOS)
    private func key(_ key: Rules.Key) -> KeyPress.Result {
        let from = current ?? Rules.landing(shown, playing: playingKey, filter: selectedIndex)
        setStop(Rules.move(from, key, filters: chips.count, dimmed: Set(chips.indices.filter { chips[$0].dimmed }), rows: shown.count,
                           show: showAt != nil, selected: selectedIndex))
        return .handled
    }

    /// Return: a filter switches, a row plays, Show them lists the rest.
    private func press() -> KeyPress.Result {
        switch current {
        case .filter(let i): if chips.indices.contains(i) { pick(chips[i].filter) }
        case .row(let i): if shown.indices.contains(i) { choose(shown[i].key) }
        case .show: model.showLarger(foot?.lists ?? true)
        case nil: return .ignored
        }
        return .handled
    }
    #endif
}

private extension VersionStatus {
    var isTorrent: Bool { if case .torrent = self { true } else { false } }
}

/// The size filter's foot under a versions list (2.4.6): how many it left out and over what size, and Show them;
/// Hide them while they are listed. `showLarger` gets what the button sends.
struct LargerFoot: View {
    let foot: VersionsPanelRules.Foot
    let showLarger: (Bool) -> Void

    var body: some View {
        HStack(spacing: 12) {
            Glyph(foot.lists ? "eye-off" : "eye", size: 18).foregroundStyle(Theme.Palette.muted).accessibilityHidden(true)
            Text(foot.line).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            let words = StreamChoice.words.page.larger
            Button(foot.lists ? words.show : words.hide) { showLarger(foot.lists) }.buttonStyle(ChipStyle(selected: false))
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous).fill(Theme.Palette.surface))
        .accessibilityElement(children: .contain)
    }
}
