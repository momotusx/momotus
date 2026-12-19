import Foundation

/// The versions panel over the player (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3, design round 3 B11):
/// quality filters with their counts, one line per version in fixed columns, and the size filter's foot (2.4.6).
/// Every word is the shared words'.
enum VersionsPanelRules {
    /// A filter: every version, one quality section ("uhd", "fhd", "hd", "other"), or those a direct link plays.
    enum Filter: Hashable { case all, section(String), direct }

    /// A filter as drawn: its word, its count, and what a screen reader says ("1080p, 4 versions"); dimmed and passed
    /// over by the focus when it lists nothing and the size filter hid nothing there.
    struct Chip: Hashable {
        let filter: Filter
        let label: String
        let count: Int
        let spoken: String
        var dimmed = false
    }

    /// A keyboard stop: a filter by its place, a row by its place in the filter, or Show them.
    enum Stop: Hashable { case filter(Int), row(Int), show }
    enum Key { case up, down, left, right }

    /// The panel's room: TV 1260 of 1920, a phone held across 640 of 844 (upright it takes the width), a Mac or an
    /// iPad about as much as a phone, held between 560 and 880.
    enum Form { case tv, phone, wide }

    /// An upright phone: the panel is a sheet over the screen's lower half, the film above it (as on Android and the
    /// web), its filters wrapped, no column head, and the playing row its check alone.
    static func sheet(window: CGSize, form: Form) -> Bool { form == .phone && window.height > window.width }
    static let sheetShare: CGFloat = 0.5
    /// A sheet's fixed columns (Shared by, Starts, Size, Playing, its check alone); the badges take the rest, Best pick
    /// whole on a 390 pt phone.
    static let sheetColumns: (sharedBy: CGFloat, starts: CGFloat, size: CGFloat, playing: CGFloat) = (52, 120, 48, 16)

    static let qualities = ["uhd", "fhd", "hd", "other"]

    private static var words: StreamChoiceWords { StreamChoice.words }

    static func width(window: CGSize, form: Form) -> CGFloat {
        switch form {
        case .tv: window.width * 1260 / 1920
        case .phone: window.height > window.width ? window.width : window.width * 640 / 844
        case .wide: min(window.width, max(560, min(window.width * 0.62, 880)))
        }
    }

    /// Every version the panel lists, in the page's order (an empty state's dimmed rows, then the plugins' and the
    /// Archive's); the pick first when the rows do not hold it, and marked Best pick wherever it is.
    static func rows(_ s: VersionsSnapshot?, held: [String: [String]]? = nil) -> [VersionRow] {
        guard let s else { return [] }
        let pick = s.empty == nil ? s.recommended : nil
        var listed = VersionWords.sections(s, held: held).flatMap(\.rows).map { row in
            var row = row
            if row.key == pick?.key { row.pick = true }
            return row
        }
        // The size filter counts the Archive's versions too, so Show them can list one under any quality.
        for row in s.archive?.rows ?? [] where !listed.contains(where: { $0.key == row.key }) { listed.append(row) }
        if var pick, !listed.contains(where: { $0.key == pick.key }) {
            pick.pick = true
            listed.insert(pick, at: 0)
        }
        return listed
    }

    /// A row's quality section, as the size filter counts it: the row's own (`section`, every source's), else the
    /// core's sections', else by its quality word as the core splits heights (2160 and up, 1080 and 1440, under
    /// 1080, none stated).
    static func section(_ row: VersionRow, in s: VersionsSnapshot?) -> String {
        if let section = row.section { return section }
        if let quality = s?.sections?.first(where: { $0.keys.contains(row.key) })?.quality { return quality }
        switch row.quality {
        case "4K": return "uhd"
        case "1440p", "1080p": return "fhd"
        case "720p", "SD": return "hd"
        default: return "other"
        }
    }

    /// The rows a filter lists, in the list's order.
    static func rows(_ filter: Filter, _ all: [VersionRow], in s: VersionsSnapshot?) -> [VersionRow] {
        switch filter {
        case .all: all
        case .section(let quality): all.filter { section($0, in: s) == quality }
        case .direct: all.filter { $0.playsAs == "direct" }
        }
    }

    /// All, the four quality sections always (as the design's), then Direct links when a direct link plays any or the
    /// size filter hid one; each with its count. One that lists none is dimmed, unless the size filter emptied it: then
    /// it opens on why.
    static func filters(_ all: [VersionRow], in s: VersionsSnapshot?) -> [Chip] {
        let sections = qualities.map { q in chip(.section(q), words.page.sections[q] ?? q, rows(.section(q), all, in: s).count, in: s) }
        let direct = chip(.direct, words.kind.direct, rows(.direct, all, in: s).count, in: s)
        return [chip(.all, words.kind.all, all.count, in: s)] + sections + (direct.count > 0 || hidden(.direct, s) > 0 ? [direct] : [])
    }

    private static func chip(_ filter: Filter, _ label: String, _ count: Int, in s: VersionsSnapshot?) -> Chip {
        let spoken = words.kind.a11y.replacingOccurrences(of: "{kind}", with: label)
            .replacingOccurrences(of: "{versions}", with: StreamChoice.counted("versions", count))
        return Chip(filter: filter, label: label, count: count, spoken: spoken, dimmed: filter != .all && count == 0 && hidden(filter, s) == 0)
    }

    /// How many the size filter left out of a filter: a section's by its quality, Direct links' those a link plays.
    static func hidden(_ filter: Filter, _ s: VersionsSnapshot?) -> Int {
        guard let hidden = s?.largerHidden else { return 0 }
        let by = hidden.byQuality
        return switch filter {
        case .all: hidden.count
        case .direct: hidden.direct
        case .section("uhd"): by.uhd
        case .section("fhd"): by.fhd
        case .section("hd"): by.hd
        case .section: by.other
        }
    }

    /// The filter the panel opens on: the playing version's section, or All when the list does not hold it.
    static func opening(_ all: [VersionRow], playing: String?, in s: VersionsSnapshot?) -> Filter {
        guard let row = all.first(where: { $0.key == playing }) else { return .all }
        return .section(section(row, in: s))
    }

    /// Where the keys land as the panel opens: the playing row, else the first, else the filter on.
    static func landing(_ shown: [VersionRow], playing: String?, filter: Int) -> Stop {
        if let i = shown.firstIndex(where: { $0.key == playing }) { return .row(i) }
        return shown.isEmpty ? .filter(filter) : .row(0)
    }

    /// One key: Up and Down by row, Up from the first row to the filter on, Left and Right along the filters past the
    /// dimmed ones, Down past the last row to Show them (when the foot shows).
    static func move(_ from: Stop, _ key: Key, filters: Int, dimmed: Set<Int> = [], rows: Int, show: Bool, selected: Int) -> Stop {
        switch (from, key) {
        case (.filter(let i), .left): .filter(stride(from: i - 1, through: 0, by: -1).first { !dimmed.contains($0) } ?? i)
        case (.filter(let i), .right): .filter((i + 1..<max(filters, i + 1)).first { !dimmed.contains($0) } ?? i)
        case (.filter, .down): rows > 0 ? .row(0) : show ? .show : from
        case (.row(let i), .up): i > 0 ? .row(i - 1) : .filter(selected)
        case (.row(let i), .down): i < rows - 1 ? .row(i + 1) : show ? .show : from
        case (.show, .up): rows > 0 ? .row(rows - 1) : .filter(selected)
        default: from
        }
    }

    /// A quality section or Direct links the size filter emptied: "All 3 4K versions are over 10 GB", "All 3 direct
    /// link versions are over 10 GB"; nil while it lists any, or when the filter hid none of it.
    static func emptied(_ filter: Filter, shown: Int, _ s: VersionsSnapshot?) -> String? {
        guard shown == 0, filter != .all, let overBytes = s?.largerHidden?.overBytes else { return nil }
        let n = hidden(filter, s)
        let word: String? = switch filter {
        case .section(let quality): words.page.sections[quality]
        case .direct: words.page.by["direct"]
        case .all: nil
        }
        guard n > 0, let word else { return nil }
        return StreamChoice.pair(words.page.larger.emptied, n, ["quality": lowered(word), "size": StreamChoice.bytes(overBytes)])
    }

    /// A filter's word inside a line: its first letter in lower case ("other", "direct link"); 4K and 1080p stay.
    private static func lowered(_ word: String) -> String {
        word.prefix(1).lowercased() + word.dropFirst()
    }

    /// The foot under every versions list: what the size filter left out, with Show them; or, while `showLarger`
    /// lists them, that they are listed, with Hide them.
    enum Foot: Equatable {
        /// "3 versions over 10 GB are not listed", and Show them.
        case hidden(String)
        /// "Versions over 10 GB are listed", and Hide them.
        case listed(String)

        var line: String {
            switch self {
            case .hidden(let line): line
            case .listed(let line): line
            }
        }

        /// What its button sends with `showLarger`: true lists them, false leaves them out again.
        var lists: Bool { if case .hidden = self { true } else { false } }
    }

    /// Where Show them is: on the emptied line while one shows (the foot keeps its words), else on the foot; one
    /// button, one keyboard stop.
    enum ShowAt: Equatable { case emptied, foot }
    static func showAt(emptied: String?, foot: Foot?) -> ShowAt? {
        emptied != nil ? .emptied : foot != nil ? .foot : nil
    }

    /// The player closes: versions it listed over the cap are left out again, so the Versions page and Play under
    /// it never pick one the viewer only asked to see in the panel.
    static func leave(_ s: VersionsSnapshot?, showLarger: (Bool) -> Void) {
        if s?.showingLarger == true { showLarger(false) }
    }

    /// The foot: while `showingLarger`, the profile's cap (`streams.hideOverBytes`) and Hide them; else the count and
    /// the cap the filter used, and Show them; nil when the filter hid none, and while listed with no cap to name (Any
    /// size, or the profile not read yet), since Hide them alone would not say what it hides.
    static func foot(_ s: VersionsSnapshot?, cap: Int64?) -> Foot? {
        if s?.showingLarger == true { return StreamChoice.fill(words.page.larger.showing, ["size": cap.map(StreamChoice.bytes)]).map(Foot.listed) }
        guard let hidden = s?.largerHidden, hidden.count > 0 else { return nil }
        return StreamChoice.pair(words.page.larger.foot, hidden.count, ["size": StreamChoice.bytes(hidden.overBytes)]).map(Foot.hidden)
    }

    /// Shared by: the people sharing a torrent ("1,204", said "shared by 1,204 people"), else its kind's word.
    static func sharedBy(_ row: VersionRow) -> (cell: String, spoken: String) {
        if case .torrent(let seeds?) = row.status {
            let people = StreamChoice.counted("people", seeds)
            return (StreamChoice.grouped(seeds), words.page.source["shared"]?.replacingOccurrences(of: "{people}", with: people) ?? people)
        }
        let word = words.page.by[row.playsAs] ?? ""
        return (word, word)
    }

    /// Starts: the core's line with its tone, "On this device" for the version kept here.
    static func starts(_ row: VersionRow) -> (text: String, tone: VersionWords.Tone)? {
        if let kept = row.onDevice { return (kept, .ok) }
        return row.line.flatMap { StreamChoice.lineWords($0) }.map { ($0.text, $0.tone) }
    }

    /// The badges a row tries, widest first, until one fits its column: every one, then without Best pick (the
    /// tint and the spoken label still say it), then the last dropped in turn; the quality goes last.
    static func badgeChoices(_ badges: [VersionWords.Badge]) -> [[VersionWords.Badge]] {
        let rest = badges.filter { $0.text != words.page.bestPick }
        var choices = [badges]
        if rest.count < badges.count, !rest.isEmpty { choices.append(rest) }
        return choices + (1..<max(rest.count, 1)).reversed().map { Array(rest.prefix($0)) }
    }

    /// A row as a screen reader says it, every column in full: its badges and language, who shares it, how it
    /// starts, its size, and Playing.
    static func spoken(_ row: VersionRow, playing: Bool) -> String {
        let parts: [String?] = VersionWords.badges(row).map(\.text) + [
            VersionWords.languageTag(row), sharedBy(row).spoken, starts(row)?.text, row.sizeBytes.map(StreamChoice.bytes),
            playing ? words.page.playing : nil,
        ]
        return parts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}
