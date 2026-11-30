import Foundation
import Testing

// The next episode's Versions open at the core's Ready and are the ones Next plays from (plans/idle-prefetch.md 2.1).

private let current = PlayTargetInfo(
    kind: "series", itemId: "tt1", videoId: "tt1:1:3", title: "Show", poster: nil, resumeMs: 600_000, season: 1, episode: 3)
private let next = NextEpisode(videoId: "tt1:1:4", title: "Four", season: 1, episode: 4, thumbnail: nil)

@Test func nothingIsHeldBeforeReadyAndFromReadyOnTheNextEpisodeIs() {
    #expect(NextHold.target(ready: false, current: current, next: next, downloaded: false) == nil)
    let held = NextHold.target(ready: true, current: current, next: next, downloaded: false)
    // The very target Next asks for, so its held Versions serve it.
    #expect(held == NextHold.target(current: current, next: next))
    #expect(held?.videoId == "tt1:1:4")
    #expect(held?.itemId == "tt1")
    #expect(held?.resumeMs == nil)
}

@Test func noNextEpisodeOrOneDownloadedHereHoldsNothing() {
    #expect(NextHold.target(ready: true, current: current, next: nil, downloaded: false) == nil)
    #expect(NextHold.target(ready: true, current: current, next: next, downloaded: true) == nil)
}

@Test func heldVersionsServeNextOnlyForTheSameVideoAndBingeGroup() {
    let target = NextHold.target(current: current, next: next)
    #expect(NextHold.serves(target, "line|1080p", failed: false, next: target, binge: "line|1080p"))
    #expect(!NextHold.serves(target, "line|1080p", failed: false, next: target, binge: "line|2160p"))
    // Held Versions that failed to open are never Next's: it opens its own.
    #expect(!NextHold.serves(target, "line|1080p", failed: true, next: target, binge: "line|1080p"))
    let other = NextHold.target(current: current, next: NextEpisode(videoId: "tt1:2:1", title: "One", season: 2, episode: 1, thumbnail: nil))
    #expect(!NextHold.serves(target, nil, failed: false, next: other, binge: nil))
}
