/// What the app asks the core to get ready while the device is idle (plans/idle-prefetch.md 2.3.1): Continue
/// Watching's first item as Home shows, and a title page's resume. The core checks the rest (a torrent played here
/// before, what the device holds, the network and the setting).
struct Prepare: Hashable, Sendable {
    let kind: String
    let itemId: String
    let videoId: String

    /// Continue Watching's first tile, when it is Home's first row and names its video.
    static func continueFirst(_ rows: [HomeRow]) -> Prepare? {
        guard let first = rows.first, first.rowId == "continue-watching", let tile = first.tiles.first,
              let video = tile.videoId else { return nil }
        return Prepare(kind: tile.kind, itemId: tile.id, videoId: video)
    }

    /// A title page's Play target when it resumes.
    static func resume(kind: String, itemId: String, target: PlayTarget?) -> Prepare? {
        guard let target, target.resumeMs != nil else { return nil }
        return Prepare(kind: kind, itemId: itemId, videoId: target.videoId)
    }

    /// Sent without waiting: it is idle work, and nothing shows for it. The core keeps what it prepared, runs or
    /// gave up on, so asking again costs it a disk read.
    @MainActor func send(_ core: CoreClient) {
        Task { try? await core.perform("prepare", ["kind": kind, "itemId": itemId, "videoId": videoId]) }
    }
}
