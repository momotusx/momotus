import Foundation

// The versions and subtitles the panel and menu tests read, as the core's JSON: shared by the rule tests
// (Tests/VersionsPanelTests.swift) and the shots drawn from the real views (ShotTests/ShotTests.swift).

enum PanelFixtures {
    /// A row: `quality`, a torrent with `seeds` (nil: a direct link), and its size in GB.
    static func row(_ key: String, _ quality: String, seeds: Int? = 12, gb: Double? = 2, line: String? = "quick") -> String {
        let status = seeds.map { #"{"kind": "torrent", "seeds": \#($0)}"# } ?? #"{"kind": "direct"}"#
        let kind = seeds == nil ? "direct" : "torrent"
        let size = gb.map { String(Int64($0 * 1_073_741_824)) } ?? "null"
        let said = line.map { #", "line": {"kind": "\#($0)"}"# } ?? ""
        return #"{"key": "\#(key)", "quality": "\#(quality)", "features": [], "sizeBytes": \#(size), "status": \#(status), "kind": "\#(kind)", "via": "Sample Source", "releaseName": "A.mkv", "languages": [], "reasons": [], "group": "best", "failoverCount": 0\#(said)}"#
    }

    /// A snapshot with the pick `a` (1080p), rows a to e in their sections and, when given, what the size filter hid.
    static func versions(hidden: String? = nil, showing: Bool? = nil, pickInRows: Bool = true) -> String {
        let pick = row("a", "1080p", seeds: 1204, gb: 4)
        let rows = [pickInRows ? pick : nil, row("b", "1080p"), row("c", "720p"), row("d", "4K", gb: 9), row("e", "WEB-DL", seeds: nil, gb: nil)]
            .compactMap { $0 }.joined(separator: ", ")
        let larger = (hidden.map { #", "largerHidden": \#($0)"# } ?? "") + (showing.map { #", "showingLarger": \#($0)"# } ?? "")
        return #"""
            {"recommended": \#(pick), "rows": [\#(rows)], "pendingAddons": [], "slowAddons": [], "failedAddons": [], "done": true, "frozen": true,
             "sections": [{"quality": "uhd", "keys": ["d"]}, {"quality": "fhd", "keys": [\#(pickInRows ? #""a", "# : "")"b"]}, {"quality": "hd", "keys": ["c"]}, {"quality": "other", "keys": ["e"]}]\#(larger)}
            """#
    }

    /// Three 4K versions over 10 GB, left out of the list.
    static let fourKHidden = #"{"count": 3, "overBytes": 10737418240, "byQuality": {"uhd": 3, "fhd": 0, "hd": 0, "other": 0}, "direct": 0}"#

    /// A subtitle file as the core lists it: the menu tests' five (Tests/SubtitleMenuTests.swift), the first English
    /// one matching the file and made for the hard of hearing, so its badges show.
    static func subtitle(_ n: Int, _ lang: String, _ language: String, _ name: String, _ native: String, hashMatch: Bool = false,
                         hearingImpaired: Bool = false) -> String {
        #"{"delayMs": 0, "fits": false, "forced": false, "hashMatch": \#(hashMatch), "hearingImpaired": \#(hearingImpaired), "label": null, "lang": "\#(lang)", "language": "\#(language)", "languageName": "\#(name)", "madeForFps": null, "name": "\#(name) \#(n)", "nativeName": "\#(native)", "ratio": 1.0, "release": null, "sameSource": null, "source": "OpenSubtitles v3", "timing": null, "url": "http://127.0.0.1:1/sub/\#(n).vtt"}"#
    }

    static let subtitles = [
        subtitle(1, "eng", "en", "English", "English", hashMatch: true, hearingImpaired: true), subtitle(2, "eng", "en", "English", "English"),
        subtitle(3, "tur", "tr", "Turkish", "Türkçe"), subtitle(4, "ger", "de", "German", "Deutsch"), subtitle(5, "fre", "fr", "French", "Français"),
    ]

    /// The player while its version starts, with those subtitles: no URL, so nothing loads.
    static func playback(subtitles: [String] = subtitles) -> String {
        #"{"attempt": 1, "attempts": [], "audio": [], "audioDescription": false, "audioLanguages": [], "autoSecondSubtitle": null, "autoSubtitle": null, "bingeGroup": null, "chooseAnother": false, "container": null, "empty": null, "engine": null, "filename": null, "key": "a", "listen": false, "manifest": false, "moved": null, "next": null, "nextAtMs": null, "offer": null, "phase": "resolving", "reopened": false, "resumeMs": null, "retries": 0, "segments": [], "sizeBytes": null, "spokenLanguage": null, "start": null, "startBudgetEndsAt": 0, "startSubtitleFailed": false, "subtitleNotes": [], "subtitles": [\#(subtitles.joined(separator: ", "))], "subtitlesPending": false, "trakt": "off", "trying": null, "url": null}"#
    }
}
