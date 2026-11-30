import Testing

// What Home and a title page ask the core to get ready (plans/idle-prefetch.md 2.3.1), as Android's PrepareTest.

private func tile(_ id: String, _ videoId: String?) -> Tile {
    Tile(
        id: id, kind: "series", name: id, poster: nil, posterFallback: nil, background: nil, logo: nil, posterShape: "landscape",
        releaseInfo: nil, progress: nil, videoId: videoId, rating: nil, ratings: nil)
}

private func row(_ id: String, _ tiles: Tile...) -> HomeRow {
    HomeRow(rowId: id, title: "T", source: "", state: .ready, tiles: tiles)
}

@Test func homeAsksForContinueWatchingsFirstItemOnly() {
    let rows = [row("continue-watching", tile("tt1", "tt1:1:2"), tile("tt2", "tt2:1:1")), row("a:movie:top", tile("tt3", nil))]
    #expect(Prepare.continueFirst(rows) == Prepare(kind: "series", itemId: "tt1", videoId: "tt1:1:2"))
    #expect(Prepare.continueFirst(Array(rows.dropFirst())) == nil, "no Continue Watching")
    #expect(Prepare.continueFirst([row("continue-watching", tile("tt1", nil))]) == nil, "no video")
    #expect(Prepare.continueFirst([]) == nil)
}

@Test func aTitlePageAsksForItsResumeOnly() {
    let resume = PlayTarget(videoId: "tt1", label: "Resume", resumeMs: 60_000, leftMs: nil)
    #expect(Prepare.resume(kind: "movie", itemId: "tt1", target: resume) == Prepare(kind: "movie", itemId: "tt1", videoId: "tt1"))
    #expect(Prepare.resume(kind: "movie", itemId: "tt1", target: PlayTarget(videoId: "tt1", label: "Play", resumeMs: nil, leftMs: nil)) == nil)
    #expect(Prepare.resume(kind: "movie", itemId: "tt1", target: nil) == nil)
}

@MainActor @Test func eachTargetIsAskedOnce() {
    let target = Prepare(kind: "movie", itemId: "tt-once", videoId: "tt-once")
    #expect(target.firstAsk())
    #expect(!target.firstAsk())
    #expect(Prepare(kind: "movie", itemId: "tt-once", videoId: "tt-other").firstAsk())
}
