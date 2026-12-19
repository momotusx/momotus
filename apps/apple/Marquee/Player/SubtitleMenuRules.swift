import Foundation

/// The subtitle menu the Subtitles pill opens (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2, design round 3
/// C3): a search field, Off, every language with subtitles, one of them open in place on its files, and a foot with
/// the timing, Style, Second line and All subtitle options. Pure, so a key walk is a test.
enum SubtitleMenuRules {
    private static var words: StreamChoiceWords.Player.Menu { StreamChoice.words.player.menu }

    // MARK: the list

    /// Every language with subtitles in the menu's order: the one on, the profile's subtitle languages in their
    /// order, then the core's; the strip's order without its cap. The other line's language is never listed.
    static func languages(_ all: [TrackPicker.Language], on: String?, preferred: [String]) -> [TrackPicker.Language] {
        BarRules.chips(all, on: on, preferred: preferred, cap: .max)
    }

    /// What the menu shows besides Off: the list, the core still looking with none found yet, or none at all.
    enum State: Equatable { case list, looking, none }

    static func state(languages: Int, pending: Bool, ready: Bool) -> State {
        if languages > 0 { return .list }
        return pending || !ready ? .looking : .none
    }

    /// The search field's words: "Search 5 languages".
    static func searchPrompt(_ count: Int) -> String {
        words.search.replacingOccurrences(of: "{languages}", with: StreamChoice.counted("languages", count))
    }

    /// The languages a search leaves, by the picker's own rule.
    static func shown(_ languages: [TrackPicker.Language], query: String) -> [TrackPicker.Language] {
        languages.filter { TrackPicker.matches($0, query) }
    }

    /// A search that leaves one language opens it; an empty search or several results open nothing by themselves.
    static func searchOpens(_ shown: [TrackPicker.Language], query: String) -> String? {
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty, shown.count == 1 else { return nil }
        return shown[0].language
    }

    /// The search changed: its one result opens; a language it hides closes, and a focus on a row it hid goes to the
    /// search field, so Back never aims at a row out of sight.
    static func afterSearch(_ shown: [TrackPicker.Language], query: String, open: String?, focus: Row?) -> (open: String?, focus: Row?) {
        let open = searchOpens(shown, query: query) ?? (shown.contains { $0.language == open } ? open : nil)
        guard let focus, !order(shown, open: open, search: true).contains(focus), ![.style, .second, .all].contains(focus) else { return (open, focus) }
        return (open, .search)
    }

    /// Pressing a language opens it in place, closing the one open; pressing the open one closes it.
    static func toggle(open: String?, _ tag: String) -> String? { open == tag ? nil : tag }

    // MARK: a file's badges

    /// A badge's look: `strong` white (Matches this file), `tinted` on a light fill (Same source, the timing), `plain`
    /// muted words (Hard of hearing, Forced).
    enum Tone: Equatable { case strong, tinted, plain }

    struct Badge: Equatable {
        let text: String
        let tone: Tone
        let glyph: String?
    }

    /// A file's badges, in the menu's order: Matches this file, Same release group, Same source (never beside Matches
    /// this file), the automatic timing (`atRest`: the track would be drawn at it: any track not on, and the one on
    /// while it sits at its rest), Hard of hearing, Forced.
    static func badges(_ t: SubtitleTrack, atRest: Bool) -> [Badge] {
        let b = words.badges
        var out: [Badge] = []
        if t.hashMatch == true { out.append(Badge(text: b.matchesFile, tone: .strong, glyph: "circle-check")) }
        if t.fits == true { out.append(Badge(text: b.sameGroup, tone: .tinted, glyph: nil)) }
        if t.hashMatch != true, let family = t.sameSource, let word = words.families[family] {
            out.append(Badge(text: b.sameSource.replacingOccurrences(of: "{family}", with: word), tone: .tinted, glyph: "film"))
        }
        if atRest, let automatic = t.timing {
            let fps = abs(automatic.ratio - 1) > 1e-6 ? PlayerLayout.madeForFps(ratio: automatic.ratio) : nil
            let text = fps.map { b.convertedFrom.replacingOccurrences(of: "{fps}", with: $0) } ?? b.timingAdjusted
            out.append(Badge(text: text, tone: .tinted, glyph: "clock"))
        }
        if t.hearingImpaired { out.append(Badge(text: b.hearingImpaired, tone: .plain, glyph: nil)) }
        if t.forced { out.append(Badge(text: b.forced, tone: .plain, glyph: nil)) }
        return out
    }

    /// A file's line read out: its name, then every badge.
    static func spoken(_ title: String, _ badges: [Badge]) -> String {
        ([title] + badges.map(\.text)).joined(separator: ", ")
    }

    // MARK: rows and keys

    /// The menu's rows: the vertical list (search, Off, each language and the open one's files, by the picker's
    /// option ids), then the foot, one row Left and Right move along.
    enum Row: Hashable {
        case search, off, language(String), option(Int)
        case style, second, all
    }

    /// The list's rows in order: the search field while there is a list, Off, each language and, under the open one,
    /// its files (the file's own first, then the core's best first).
    static func order(_ shown: [TrackPicker.Language], open: String?, search: Bool) -> [Row] {
        var rows: [Row] = (search ? [.search] : []) + [.off]
        for l in shown {
            rows.append(.language(l.language))
            if l.language == open {
                rows += l.file.map { .option(TrackPicker.fileRow + $0.index) } + l.tracks.indices.map { .option($0) }
            }
        }
        return rows
    }

    /// The foot's rows: Style (not for a subtitle drawn as pictures), Second line (while a first line takes one), All
    /// subtitle options.
    static func foot(style: Bool, second: Bool) -> [Row] {
        (style ? [.style] : []) + (second ? [.second] : []) + [.all]
    }

    /// Where the menu opens: on the file on, its language open; else on Off.
    static func landing(_ languages: [TrackPicker.Language], subtitle: SubtitleTrack?, fileIndex: Int?) -> (open: String?, row: Row) {
        guard let tag = TrackPicker.chosen(languages, subtitle: subtitle, fileIndex: fileIndex),
              let l = languages.first(where: { $0.language == tag })
        else { return (nil, .off) }
        if case .option(let id) = TrackPicker.landing(l, subtitle: subtitle, fileIndex: fileIndex) { return (tag, .option(id)) }
        return (tag, .language(tag))
    }

    enum Key { case up, down, left, right, enter, back }

    enum Act: Equatable {
        case focus(Row)
        /// Open or close a language in place.
        case toggle(String)
        case turnOn(TrackPicker.Option)
        case off
        /// A foot row pressed.
        case press(Row)
        /// Back with a language open: it closes, the focus on its row.
        case closeLanguage(String)
        case close
        case none
    }

    /// A remote's or keyboard's press: Up and Down by row, Up from the first row stays there (the search field heads
    /// the list), Down from the last row into the foot and Up from the foot back to the last row; Left and Right along
    /// the foot only (the search field keeps them); OK on a language opens or closes it, on a file turns it on (the
    /// menu stays), on Off turns subtitles off; Back closes an open language, then the menu.
    static func key(_ key: Key, focus: Row?, order: [Row], foot: [Row], languages: [TrackPicker.Language], open: String?) -> Act {
        let inFoot = focus.flatMap(foot.firstIndex(of:))
        switch key {
        case .up, .down:
            if inFoot != nil { return key == .up ? order.last.map(Act.focus) ?? .none : .none }
            guard !order.isEmpty else { return foot.first.map(Act.focus) ?? .none }
            guard let at = focus.flatMap(order.firstIndex(of:)) else { return .focus(order[key == .down ? 0 : order.count - 1]) }
            if key == .down { return at + 1 < order.count ? .focus(order[at + 1]) : foot.first.map(Act.focus) ?? .none }
            return .focus(order[max(0, at - 1)])
        case .left, .right:
            guard let at = inFoot else { return .none }
            let next = at + (key == .right ? 1 : -1)
            return foot.indices.contains(next) ? .focus(foot[next]) : .none
        case .enter:
            guard let focus else { return .none }
            switch focus {
            case .off: return .off
            case .language(let tag): return .toggle(tag)
            case .option(let id):
                let l = languages.first { $0.language == open }
                if case .turnOn(let option) = TrackPicker.press(.option(id), languages: languages, open: l) { return .turnOn(option) }
                return .none
            case .style, .second, .all: return .press(focus)
            case .search: return .none
            }
        case .back:
            return open.map(Act.closeLanguage) ?? .close
        }
    }
}
