import SwiftUI

/// The subtitle menu the Subtitles pill opens (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2, design round 3
/// C3), the rules in `SubtitleMenuRules`: a search field, Off, every language with subtitles (one open in place on its
/// files, badges right), then the foot: the timing, Style (Size and Position), Second line and All subtitle options.
/// A popover on the Mac and iPad, anchored over the pill on the iPhone, drawn here over the bar on tvOS, where the
/// remote moves the focus and Back closes an open language, then the menu.
struct SubtitleMenuPanel: View {
    let model: PlayerModel
    /// An upright phone: Position does nothing there (D7).
    var upright = false
    /// The menu's tallest; its list scrolls inside.
    var maxHeight: CGFloat = 560
    /// The window's room across: an upright phone is narrower than the menu.
    var maxWidth: CGFloat = .infinity
    /// Today's full picker, on its first line or (`second`) its Second line tab.
    let allOptions: (_ second: Bool) -> Void
    let close: () -> Void
    @State private var query = ""
    @State private var open: String?
    @FocusState private var focus: Row?
    /// The keyboard's row on the Mac, where a plain button takes no focus without Full Keyboard Access: the panel
    /// holds the focus and moves this highlight (it mirrors `focus` elsewhere).
    @State private var current: Row?
    @FocusState private var panelFocused: Bool

    typealias Row = SubtitleMenuRules.Row
    private var w: StreamChoiceWords.Player { StreamChoice.words.player }
    private var bar: StreamChoiceWords.Player.Bar { w.bar }

    // MARK: the data

    /// The first line's languages: the other line's own is listed nowhere here.
    private var all: [TrackPicker.Language] {
        TrackPicker.lineLanguages(
            .first, tracks: model.playback?.subtitles ?? [], file: model.fileTextTracks, first: nil,
            second: model.secondOn ? model.secondLanguage : nil)
    }

    private var on: String? { TrackPicker.chosen(all, subtitle: model.subtitle, fileIndex: model.textTrack) }
    private var listed: [TrackPicker.Language] { SubtitleMenuRules.languages(all, on: on, preferred: model.subtitleLanguages) }
    private var shown: [TrackPicker.Language] { SubtitleMenuRules.shown(listed, query: query) }
    private var state: SubtitleMenuRules.State {
        SubtitleMenuRules.state(
            languages: listed.count, pending: model.playback?.subtitlesPending == true, ready: model.playback?.phase == "ready")
    }

    private var order: [Row] { SubtitleMenuRules.order(shown, open: open, search: state == .list) }
    private var foot: [Row] { SubtitleMenuRules.foot(style: !model.pictureFirst, second: model.firstOn && !model.pictureFirst) }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if state == .list { searchField }
            list
            if !compact { footRule; footView }
        }
        .padding(menuPadding)
        .frame(width: min(menuWidth, maxWidth))
        .frame(maxHeight: maxHeight)
        .fixedSize(horizontal: false, vertical: true)
        .foregroundStyle(Theme.Palette.text)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(bar.names.subtitles)
        #if os(macOS)
        // The panel takes the keys, so Esc and the arrows are the menu's, never the player's under it.
        .focusable(interactions: .edit)
        .focusEffectDisabled()
        .focused($panelFocused)
        .onKeyPress(.downArrow) { key(.down) }
        .onKeyPress(.upArrow) { key(.up) }
        .onKeyPress(.rightArrow) { key(.right) }
        .onKeyPress(.leftArrow) { key(.left) }
        .onKeyPress(.escape) { key(.back) }
        .onKeyPress(.return) { key(.enter) }
        #endif
        #if os(tvOS)
        .onExitCommand { run(SubtitleMenuRules.key(.back, focus: focus, order: order, foot: foot, languages: all, open: open)) }
        .defaultFocus($focus, SubtitleMenuRules.landing(all, subtitle: model.subtitle, fileIndex: model.textTrack).row)
        #endif
        .onChange(of: query) {
            let was = focus ?? current
            let next = SubtitleMenuRules.afterSearch(shown, query: query, open: open, focus: was)
            open = next.open
            if next.focus != was { setRow(next.focus) }
        }
        .onAppear {
            let landing = SubtitleMenuRules.landing(all, subtitle: model.subtitle, fileIndex: model.textTrack)
            open = landing.open
            setRow(landing.row)
            #if os(macOS)
            panelFocused = true
            #elseif os(tvOS)
            // The open language's files are drawn on the next pass, in a lazy stack: the focus lands once they are.
            Task { @MainActor in focus = landing.row }
            #endif
        }
    }

    /// Short of room (a phone held across): the foot scrolls with the list, so the languages keep their room.
    private var compact: Bool { maxHeight < 400 }

    private var footRule: some View {
        Rectangle().fill(Theme.Palette.line).frame(height: 1).padding(.horizontal, 10).accessibilityHidden(true)
    }

    private var menuWidth: CGFloat {
        #if os(tvOS)
        900
        #else
        420
        #endif
    }

    private var menuPadding: CGFloat {
        #if os(tvOS)
        22
        #else
        10
        #endif
    }

    // MARK: the parts

    private var searchField: some View {
        HStack(spacing: 8) {
            Glyph("search", size: 15).foregroundStyle(Theme.Palette.muted)
            TextField(SubtitleMenuRules.searchPrompt(listed.count), text: $query)
                .textFieldStyle(.plain)
                .textFont(Theme.type.callout, relativeTo: .body)
                .focused($focus, equals: .search)
                .autocorrectionDisabled()
            #if !os(tvOS)
            if !query.isEmpty {
                Button { query = "" } label: {
                    Glyph("x", size: 13).frame(minWidth: Theme.minTarget, minHeight: Theme.minTarget, alignment: .trailing)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                // The shared words have no clear-search word yet (player.menu.clearSearch is asked for).
                .accessibilityLabel("Clear the search")
            }
            #endif
        }
        .padding(.horizontal, 12)
        .frame(minHeight: Theme.minTarget)
        .background(.white.opacity(0.1), in: Capsule())
        .id(Row.search)
    }

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView(.vertical) {
                LazyVStack(alignment: .leading, spacing: 2) {
                    offRow
                    switch state {
                    case .looking:
                        HStack(spacing: 10) {
                            ProgressView().controlSize(.small).tint(Theme.Palette.muted)
                            Text(w.menu.stillLooking).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted)
                        }
                        .padding(10)
                    case .none:
                        Text(w.menu.none).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted).padding(10)
                    case .list:
                        ForEach(shown) { l in
                            languageRow(l)
                            if l.language == open { files(l) }
                        }
                        if shown.isEmpty {
                            Text(w.menu.noMatch).textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted).padding(10)
                        }
                    }
                    if compact {
                        footRule.padding(.vertical, 6)
                        footView
                    }
                }
            }
            .scrollIndicators(.hidden)
            .onChange(of: current) { _, row in if let row { withAnimation(Theme.Motion.focus) { proxy.scrollTo(row) } } }
        }
    }

    private var offRow: some View {
        let isOn = model.subtitle == nil && model.textTrack == nil
        return MenuRow(lit: lit(.off), selected: isOn, indent: false) {
            Text(bar.off).textFont(Theme.type.body, weight: isOn ? .bold : .medium, relativeTo: .body)
            Spacer(minLength: 8)
        } action: { run(.off) }
        .focused($focus, equals: .off)
        .id(Row.off)
        .accessibilityLabel(bar.off)
    }

    /// Flag, name, count; the check on the language on while it is closed; a chevron down, or up while open.
    private func languageRow(_ l: TrackPicker.Language) -> some View {
        let isOn = on == l.language
        let isOpen = open == l.language
        return MenuRow(lit: lit(.language(l.language)), selected: isOn && !isOpen, indent: false, fill: isOpen) {
            FlagMark(tag: l.language)
            Text(l.name).textFont(Theme.type.body, weight: isOn ? .bold : .medium, relativeTo: .body).lineLimit(1)
            Text("\(l.count)").monospacedDigit().textFont(Theme.type.callout, relativeTo: .callout).foregroundStyle(Theme.Palette.muted)
            Spacer(minLength: 8)
            Glyph(isOpen ? "chevron-up" : "chevron-down", size: 15).foregroundStyle(Theme.Palette.muted)
        } action: { run(.toggle(l.language)) }
        .focused($focus, equals: .language(l.language))
        .id(Row.language(l.language))
        .accessibilityLabel(TrackPicker.spoken(l, auto: isOn && model.subtitleIsAuto, selected: isOn))
        .accessibilityValue(isOpen ? bar.names.expanded : bar.names.collapsed)
    }

    /// The open language's files, one line each: the file's own first, then the core's best first.
    @ViewBuilder private func files(_ l: TrackPicker.Language) -> some View {
        ForEach(l.file, id: \.index) { f in
            fileRow(id: TrackPicker.fileRow + f.index, title: f.name, badges: [], selected: model.textTrack == f.index)
        }
        ForEach(Array(l.tracks.enumerated()), id: \.element.url) { i, t in
            let selected = model.subtitle?.url == t.url
            fileRow(id: i, title: SubtitleMenu.title(t),
                    badges: SubtitleMenuRules.badges(t, atRest: !selected || model.subtitleLine.atRest), selected: selected)
        }
    }

    private func fileRow(id: Int, title: String, badges: [SubtitleMenuRules.Badge], selected: Bool) -> some View {
        MenuRow(lit: lit(.option(id)), selected: selected, indent: true) {
            // The name and its badges on one line where they fit, else the badges under the name: the name stays whole.
            let name = Text(title).textFont(Theme.type.callout, weight: selected ? .bold : .medium, relativeTo: .callout)
                .lineLimit(1).truncationMode(.middle)
            let marks = HStack(spacing: 4) { ForEach(badges, id: \.text) { BadgeView(badge: $0) } }.fixedSize()
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { name.fixedSize(); Spacer(minLength: 8); marks }
                VStack(alignment: .leading, spacing: 4) { name; marks }.padding(.vertical, 6)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } action: { run(.turnOn(option(id))) }
        .focused($focus, equals: .option(id))
        .id(Row.option(id))
        .accessibilityLabel(SubtitleMenuRules.spoken(title, badges))
    }

    /// An option id back to what it turns on, in the open language.
    private func option(_ id: Int) -> TrackPicker.Option {
        if id >= TrackPicker.fileRow { return .file(id - TrackPicker.fileRow) }
        let l = all.first { $0.language == open }
        return l.flatMap { $0.tracks.indices.contains(id) ? TrackPicker.Option.track($0.tracks[id]) : nil } ?? .file(-1)
    }

    // MARK: the foot

    @ViewBuilder private var footView: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let key = model.timingKey { timing(key) }
            if model.styleOpen { SubtitleStyleRow(model: model, upright: upright) }
            FlowRow(spacing: 8, middle: true) {
                if foot.contains(.style) {
                    StripChip(title: bar.style, checked: model.styleOpen, choice: false) {
                        Glyph("text-align-start", size: 16)
                    } action: { run(.press(.style)) }
                    .focused($focus, equals: .style)
                    .overlay { if current == .style, focus != .style { litRing } }
                    .accessibilityAddTraits(.isButton)
                    .accessibilityValue(model.styleOpen ? bar.names.expanded : bar.names.collapsed)
                }
                if foot.contains(.second) {
                    StripChip(title: "\(w.secondLine): \(secondValue)", ghost: true, choice: false) {
                        Glyph("chevron-right", size: 14)
                    } action: { run(.press(.second)) }
                    .focused($focus, equals: .second)
                    .overlay { if current == .second, focus != .second { litRing } }
                }
                StripChip(title: w.menu.allOptions, ghost: true, choice: false) { EmptyView() } action: { run(.press(.all)) }
                    .focused($focus, equals: .all)
                    .overlay { if current == .all, focus != .all { litRing } }
            }
        }
    }

    private var litRing: some View { Capsule().strokeBorder(Theme.Palette.key, lineWidth: Theme.Focus.ring) }

    /// The second line's value: its language, Spoken language, or Off.
    private var secondValue: String {
        if model.spokenOn { return w.spokenLanguage }
        return model.secondSubtitle.map(SubtitleMenu.heading) ?? bar.off
    }

    /// The first line's 0.1 s timing, resting at the track's automatic timing, and its quiet line while it sits there.
    @ViewBuilder private func timing(_ key: String) -> some View {
        let line = model.subtitleLine
        #if os(tvOS)
        // A remote: the steps as buttons, as the full picker has them.
        HStack(spacing: Theme.Space.s) {
            Text("\(bar.names.timing) \(PlayerLayout.delayText(model.subtitleDelay))").monospacedDigit()
            Button { model.setSubtitleDelay(PlayerLayout.nudge(model.subtitleDelay, by: -PlayerLayout.subtitleStep), spoken: true) } label: {
                Label("\u{2212}0.1 s", glyph: "minus")
            }
            Button { model.setSubtitleDelay(PlayerLayout.nudge(model.subtitleDelay, by: PlayerLayout.subtitleStep), spoken: true) } label: {
                Label("+0.1 s", glyph: "plus")
            }
            if line.resetHint != nil {
                Button { model.resetTiming(second: false) } label: { Label(bar.reset, glyph: "rotate-ccw") }
            }
        }
        .buttonStyle(PillButtonStyle())
        #else
        SubtitleTimingStepper(value: model.subtitleDelay, track: key, takesFocus: false, resetHint: line.resetHint) { by, spoken in
            model.setSubtitleDelay(PlayerLayout.nudge(model.subtitleDelay, by: by), spoken: spoken)
        } reset: {
            model.resetTiming(second: false)
        }
        #endif
        if let note = line.note {
            HStack(spacing: 12) {
                Text(note).textFont(Theme.type.caption, relativeTo: .caption).foregroundStyle(Theme.Palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Button(bar.useOriginal) { model.useOriginalTiming(second: false) }
                    #if os(tvOS)
                    .buttonStyle(PillButtonStyle())
                    #else
                    .buttonStyle(.plain)
                    .textFont(Theme.type.caption, weight: .semibold, relativeTo: .caption)
                    .foregroundStyle(Theme.Palette.key)
                    .frame(minHeight: Theme.minTarget)
                    .contentShape(Rectangle())
                    #endif
            }
        }
    }

    // MARK: the actions

    private func run(_ act: SubtitleMenuRules.Act) {
        switch act {
        case .focus(let row): setRow(row)
        case .toggle(let tag):
            withAnimation(Theme.Motion.panel) { open = SubtitleMenuRules.toggle(open: open, tag) }
            setRow(.language(tag))
        case .turnOn(.file(let index)): if index >= 0 { model.selectText(index) }
        case .turnOn(.track(let track)): model.chooseSubtitle(track)
        case .off: model.chooseSubtitle(nil)
        case .press(.style): withAnimation(Theme.Motion.panel) { model.styleOpen.toggle() }
        case .press(.second): allOptions(true)
        case .press: allOptions(false)
        case .closeLanguage(let tag):
            withAnimation(Theme.Motion.panel) { open = nil }
            setRow(.language(tag))
        case .close: close()
        case .none: break
        }
    }

    /// The keyboard's row: the highlight, and the system focus where the platform gives buttons one.
    private func setRow(_ row: Row?) {
        current = row
        focus = row
        #if os(macOS)
        // Back from the search field to the rows: the panel takes the keys again.
        if row != .search {
            panelFocused = true
            Task { @MainActor in panelFocused = true }
        }
        #endif
    }

    private func lit(_ row: Row) -> Bool { focus == row || current == row }

    #if os(macOS)
    private func key(_ key: SubtitleMenuRules.Key) -> KeyPress.Result {
        let act = SubtitleMenuRules.key(key, focus: focus ?? current, order: order, foot: foot, languages: all, open: open)
        // Nothing for the rows (Left and Right in the search field): the key goes on to the field.
        if act == .none { return .ignored }
        run(act)
        return .handled
    }
    #endif
}

/// A menu row: its content, the check when it is the one on, a highlight when lit or under the pointer; a file's
/// row sits indented under its language.
private struct MenuRow<Content: View>: View {
    let lit: Bool
    let selected: Bool
    let indent: Bool
    /// The open language's own row keeps a faint fill.
    var fill = false
    @ViewBuilder let content: Content
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                content
                Glyph("check", size: 15).opacity(selected ? 1 : 0).accessibilityHidden(true)
            }
            .padding(.leading, indent ? 44 : 10)
            .padding(.trailing, 10)
            .frame(minHeight: Theme.minTarget)
            .contentShape(Rectangle())
            .background(RoundedRectangle(cornerRadius: Theme.Radius.s, style: .continuous)
                .fill(.white.opacity(lit ? 0.16 : hovered ? 0.08 : fill ? 0.08 : 0)))
        }
        .buttonStyle(FocusPlainStyle(shape: RoundedRectangle(cornerRadius: Theme.Radius.s, style: .continuous)))
        #if !os(tvOS)
        .onHover { hovered = $0 }
        #endif
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// A file's badge: Matches this file in white (outlined on the TV, where the focus fill is white too), the source and
/// the timing on a light fill, the rest as muted words.
private struct BadgeView: View {
    let badge: SubtitleMenuRules.Badge

    var body: some View {
        HStack(spacing: 4) {
            if let glyph = badge.glyph { Glyph(glyph, size: 12) }
            Text(badge.text).textFont(Theme.type.caption, weight: .semibold, relativeTo: .caption)
        }
        .lineLimit(1)
        .padding(.horizontal, badge.tone == .plain ? 0 : 7)
        .padding(.vertical, 2)
        .foregroundStyle(badge.tone == .strong ? Color.black : badge.tone == .plain ? Theme.Palette.muted : Theme.Palette.text)
        .background {
            switch badge.tone {
            case .strong:
                Capsule().fill(.white)
                #if os(tvOS)
                Capsule().strokeBorder(.black.opacity(0.5), lineWidth: 2)
                #endif
            case .tinted: Capsule().fill(.white.opacity(0.14))
            case .plain: EmptyView()
            }
        }
        .accessibilityHidden(true)
    }
}
