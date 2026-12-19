import SwiftUI

/// Settings' Subtitle look (plans/2026-12-18-subtitle-menu-versions-panel.md 2.6, design S1): every look as a tile,
/// the bundled still with the shared sample line (`looks.sample`, the same in every app) drawn on it by the player's
/// own renderer (`SubtitleBlock`), larger than life so each look reads in its tile, and the look's name under it; its
/// one line is said with the name. The one on carries a white edge and a check; a press writes `subtitleLook`, which
/// the player draws from its next cue.
struct SubtitleLookChooser: View {
    let selected: SubtitleLook
    let choose: (SubtitleLook) -> Void

    private var words: StreamChoiceWords.Looks { StreamChoice.words.looks }

    /// Four across on a TV (the design's 262 pt tiles in its column), two on a phone, as many as fit on a Mac.
    private var tileWidth: CGFloat {
        #if os(tvOS)
        280
        #else
        150
        #endif
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(words.title)
                .textFont(Theme.type.headline, weight: .semibold, relativeTo: .headline)
                .foregroundStyle(Theme.Palette.text)
                .accessibilityAddTraits(.isHeader)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: tileWidth), spacing: 12, alignment: .top)], spacing: 12) {
                ForEach(SubtitleLook.allCases, id: \.self) { look in tile(look) }
            }
        }
    }

    private func tile(_ look: SubtitleLook) -> some View {
        let w = words.look(look)
        let on = look == selected
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.m, style: .continuous)
        return Button { choose(look) } label: {
            VStack(alignment: .leading, spacing: 8) {
                // The tile's width at 16:9, the still filling it: a filled image laid out alone takes its own width.
                Color.clear
                    .aspectRatio(16 / 9, contentMode: .fit)
                    .background { LookStill() }
                    .overlay {
                        GeometryReader { geo in
                            // The sample on one line in every look: a narrow tile draws it smaller rather than wrap it.
                            ViewThatFits(in: .horizontal) {
                                ForEach(SubtitleLooks.previewSteps, id: \.self) { step in
                                    SubtitleBlock(
                                        first: words.sample, second: nil, size: .medium, look: look, insists: false, pictureHeight: geo.size.height,
                                        phone: false, fixedPoints: SubtitleLooks.previewPoints(look, stillHeight: geo.size.height) * step, side: 6)
                                        .fixedSize(horizontal: true, vertical: false)
                                }
                            }
                            .frame(width: geo.size.width, height: geo.size.height * (1 - SubtitleLooks.previewFoot), alignment: .bottom)
                        }
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.s, style: .continuous))
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(w.name)
                        .textFont(Theme.type.callout, weight: .semibold, relativeTo: .callout)
                        .foregroundStyle(Theme.Palette.text)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                    if on { Glyph("check", size: Theme.type.callout, relativeTo: .callout) }
                }
                .padding(.horizontal, 4)
            }
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background { shape.fill(.white.opacity(0.06)) }
            // The one on: a white edge inside the tile, as the design's; focus draws its own ring over it.
            .overlay { if on { shape.strokeBorder(.white, lineWidth: 3) } }
            .contentShape(shape)
        }
        .buttonStyle(FocusPlainStyle(shape: shape))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(w.name), \(w.text)")
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }
}

/// The bundled still (apps/shared/subtitle-look-still.jpg, Tears of Steel, CC BY 3.0, credited in About), loaded once.
private struct LookStill: View {
    var body: some View {
        if let image = Self.image {
            image.resizable().scaledToFill()
        } else {
            Color.black
        }
    }

    @MainActor private static let image: Image? = {
        guard let url = Bundle.main.url(forResource: "subtitle-look-still", withExtension: "jpg") else { return nil }
        #if os(macOS)
        return NSImage(contentsOf: url).map { Image(nsImage: $0) }
        #else
        return UIImage(contentsOfFile: url.path).map { Image(uiImage: $0) }
        #endif
    }()
}
