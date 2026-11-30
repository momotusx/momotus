import Foundation

/// Which next episode's Versions a play holds open (plans/idle-prefetch.md 2.1).
enum NextHold {
    /// The next episode as a target: this title, its video, no resume.
    static func target(current: PlayTargetInfo, next: NextEpisode) -> PlayTargetInfo {
        PlayTargetInfo(
            kind: current.kind, itemId: current.itemId, videoId: next.videoId, title: current.title,
            poster: current.poster, resumeMs: nil, season: next.season, episode: next.episode)
    }

    /// What to hold: from the core's Ready on, the next episode; none with no next one, or one downloaded here.
    static func target(ready: Bool, current: PlayTargetInfo, next: NextEpisode?, downloaded: Bool) -> PlayTargetInfo? {
        guard ready, let next, !downloaded else { return nil }
        return target(current: current, next: next)
    }

    /// Whether Versions held for `held` with `heldBinge` are the ones Next asks for; held ones that `failed` never are.
    static func serves(_ held: PlayTargetInfo, _ heldBinge: String?, failed: Bool, next: PlayTargetInfo, binge: String?) -> Bool {
        !failed && held.videoId == next.videoId && heldBinge == binge
    }
}
