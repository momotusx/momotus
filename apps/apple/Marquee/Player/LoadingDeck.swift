import SwiftUI

/// Sizes on the loading deck: the mock's TV numbers on the 1920 by 1080 canvas, scaled by `k` on the Mac and the iPad
/// (tvOS draws them as they are), or the phone's own (design/loading-ideas/deck.html, the web's player.css).
struct DeckSizes {
    let phone: Bool
    /// The TV canvas's scale (`LoadingRules.scale`).
    let k: CGFloat

    func px(_ tv: CGFloat, _ phone: CGFloat) -> CGFloat { self.phone ? phone : tv * k }

    /// A text size: `px`, never under the caption size, so a small window or an iPad held upright stays readable.
    func text(_ tv: CGFloat, _ phone: CGFloat) -> CGFloat { max(px(tv, phone), Theme.type.caption) }
}

/// The core's card on screen (plans/loading-deck-build.md 2, design/loading-ideas/deck.html): one renderer for every
/// kind, drawing the sections the core filled in one order (`DeckRules.sections`), a thin bar for the card's time, and
/// a crossfade from one card to the next (a cut under reduced motion; the bar still runs). Nothing in it takes focus or
/// a key, and nothing is announced when a card changes: a screen reader reaches it by swiping.
struct DeckPanel: View {
    let view: DeckView
    let sizes: DeckSizes
    /// The card's area: its width lays out the two columns.
    let width: CGFloat
    /// The phone held upright: the columns stack.
    let stacked: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let key = DeckRules.cardKey(view)
        ZStack(alignment: .bottomLeading) {
            DeckCardView(card: view.card, s: sizes, width: width, stacked: stacked)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .id(key)
                .transition(.opacity)
            if DeckRules.barShown(view) {
                DeckBar(ms: view.card.dwellMs, s: sizes)
                    .offset(y: sizes.px(24, 12))
                    .id(key)
            }
        }
        .animation(reduceMotion ? nil : Theme.Motion.panel, value: key)
        .foregroundStyle(Theme.Palette.text)
        // The card's text area is fixed: larger text sizes are kept to what it holds.
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
    }
}

/// The card's time: it fills once over the card's dwell and restarts with the next card.
private struct DeckBar: View {
    let ms: Int
    let s: DeckSizes
    @State private var full = false

    var body: some View {
        let width = s.px(120, 50)
        Capsule()
            .fill(.white.opacity(0.18))
            .overlay(alignment: .leading) {
                Capsule().fill(.white.opacity(0.6)).frame(width: full ? width : 0)
            }
            .frame(width: width, height: max(s.px(4, 2), 2))
            .clipShape(Capsule())
            .accessibilityHidden(true)
            .onAppear { withAnimation(.linear(duration: Double(ms) / 1000)) { full = true } }
    }
}

private struct DeckCardView: View {
    let card: DeckCard
    let s: DeckSizes
    let width: CGFloat
    let stacked: Bool

    var body: some View {
        let parts = DeckRules.sections(card)
        let beside = !parts.side.isEmpty
        if !beside {
            column(parts.main, beside: false)
        } else if stacked {
            VStack(alignment: .leading, spacing: s.px(90, 16)) {
                column(parts.main, beside: true)
                column(parts.side, beside: true)
            }
        } else {
            let cover = parts.side == [.cover]
            let gap = cover ? s.px(80, 24) : s.px(90, 22)
            let widths = DeckRules.columns(width: width, gap: gap, side: parts.side, cover: s.px(330, 120))
            HStack(alignment: .center, spacing: gap) {
                column(parts.main, beside: true).frame(width: widths.main, alignment: .leading)
                column(parts.side, beside: true).frame(width: widths.side, alignment: .leading)
            }
        }
    }

    private func column(_ sections: [DeckRules.Section], beside: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(sections.enumerated()), id: \.element) { index, section in
                part(section, beside: beside)
                    .padding(.top, index == 0 ? 0 : gap(section, beside: beside))
            }
        }
    }

    /// The room over each section, as the mock spaces them.
    private func gap(_ section: DeckRules.Section, beside: Bool) -> CGFloat {
        switch section {
        case .eyebrow, .cover, .map: 0
        case .title: s.px(12, 6)
        case .strip: s.px(30, 12)
        case .body: s.px(24, 10)
        case .scores: s.px(26, 10)
        case .lines: s.px(34, 12)
        case .chips: s.px(24, 10)
        case .list: s.px(14, 6)
        case .facts: beside ? s.px(22, 10) : s.px(40, 14)
        }
    }

    @ViewBuilder private func part(_ section: DeckRules.Section, beside: Bool) -> some View {
        switch section {
        case .eyebrow:
            eyebrow(card.eyebrow)
        case .title:
            Text(card.title ?? "")
                .textFont(card.big ? s.text(Theme.typeTV.hero, 30) : s.text(Theme.typeTV.title2, 22), weight: .bold, relativeTo: .title)
                .frame(maxWidth: s.px(1100, .infinity), alignment: .leading)
        case .strip:
            if let strip = card.strip {
                HStack(spacing: s.px(16, 6)) {
                    ForEach(0..<strip.count, id: \.self) { index in
                        Capsule()
                            .fill(index == strip.index ? Theme.Palette.text : .white.opacity(0.18))
                            .frame(height: max(s.px(10, 4), 4))
                    }
                }
                .frame(maxWidth: s.px(1100, 520))
                .accessibilityHidden(true)
            }
        case .body:
            Text(card.body ?? "")
                .textFont(s.text(Theme.typeTV.body, 15))
                .foregroundStyle(Theme.Palette.muted)
                .frame(maxWidth: s.px(1100, 520), alignment: .leading)
        case .scores:
            FlowRow(spacing: s.px(64, 22)) {
                ForEach(Array(card.scores.enumerated()), id: \.offset) { _, score in
                    VStack(alignment: .leading, spacing: 0) {
                        Text(score.value).textFont(s.text(64, 24), weight: .bold, relativeTo: .title)
                        Text(score.source)
                            .textFont(s.text(Theme.typeTV.callout, 13), weight: .semibold)
                            .padding(.top, s.px(10, 4))
                        if let note = score.note {
                            Text(note)
                                .textFont(s.text(Theme.typeTV.caption, Theme.typePhone.caption))
                                .foregroundStyle(Theme.Palette.dim)
                                .padding(.top, 2)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        case .lines:
            let lead = DeckRules.leadLines(card)
            VStack(alignment: .leading, spacing: lead ? s.px(18, 4) : s.px(10, 4)) {
                ForEach(Array(card.lines.enumerated()), id: \.offset) { _, spans in
                    line(spans, lead: lead)
                        .textFont(lead ? s.text(Theme.typeTV.title3, 20) : s.text(Theme.typeTV.body, 15), weight: lead ? .bold : .regular)
                        .foregroundStyle(lead ? Theme.Palette.text : Theme.Palette.muted)
                        .frame(maxWidth: s.px(1100, .infinity), alignment: .leading)
                }
            }
        case .chips:
            FlowRow(spacing: s.px(14, 8)) {
                ForEach(Array(card.chips.enumerated()), id: \.offset) { _, chip in
                    Text(chip)
                        .textFont(s.text(Theme.typeTV.callout, 13))
                        .padding(.horizontal, s.px(22, 10))
                        .padding(.vertical, s.px(10, 4))
                        .background(Capsule().fill(.white.opacity(0.16)))
                }
            }
        case .list:
            if let list = card.list {
                VStack(alignment: .leading, spacing: s.px(14, 6)) {
                    eyebrow(list.heading)
                    ForEach(Array(list.rows.enumerated()), id: \.offset) { _, row in
                        VStack(alignment: .leading, spacing: s.px(14, 6)) {
                            Rectangle().fill(Theme.Palette.line).frame(height: 1)
                            HStack(alignment: .firstTextBaseline, spacing: 16) {
                                Text(row.text).foregroundStyle(Theme.Palette.muted)
                                Spacer(minLength: 16)
                                Text(row.value).foregroundStyle(Theme.Palette.dim).lineLimit(1).fixedSize()
                            }
                            .textFont(s.text(Theme.typeTV.body, 15))
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        case .facts:
            if beside { trail } else { keyValues }
        case .cover:
            if let cover = card.cover { coverBox(cover) }
        case .map:
            if let map = card.map { DeckMapView(map: map, s: s) }
        }
    }

    private func eyebrow(_ words: String) -> some View {
        Text(words)
            .textFont(s.text(Theme.typeTV.callout, 13))
            .foregroundStyle(Theme.Palette.dim)
    }

    /// One line of spans; strong spans in bold and the full text color. Lines that are the card's whole message are
    /// bold throughout.
    private func line(_ spans: [DeckSpan], lead: Bool) -> Text {
        spans.reduce(Text(verbatim: "")) { text, span in
            text + (span.strong && !lead ? Text(verbatim: span.text).fontWeight(.semibold).foregroundStyle(Theme.Palette.text) : Text(verbatim: span.text))
        }
    }

    /// Facts in a card with one column: three to a row, the label over its value.
    private var keyValues: some View {
        let rows = stride(from: 0, to: card.facts.count, by: 3).map { Array(card.facts[$0..<min($0 + 3, card.facts.count)]) }
        return Grid(alignment: .leading, horizontalSpacing: s.px(70, 22), verticalSpacing: s.px(24, 8)) {
            ForEach(rows.indices, id: \.self) { row in
                GridRow {
                    ForEach(Array(rows[row].enumerated()), id: \.offset) { _, fact in
                        VStack(alignment: .leading, spacing: s.px(4, 2)) {
                            Text(fact.label)
                                .textFont(s.text(Theme.typeTV.caption, Theme.typePhone.caption))
                                .foregroundStyle(Theme.Palette.dim)
                            Text(fact.value).textFont(s.text(Theme.typeTV.headline, 15), weight: .semibold)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        }
    }

    /// Facts beside a column: a trail of rows, a place or a name, then its date or role (the release order).
    private var trail: some View {
        VStack(alignment: .leading, spacing: s.px(16, 6)) {
            ForEach(Array(card.facts.enumerated()), id: \.offset) { _, fact in
                HStack(alignment: .firstTextBaseline, spacing: s.px(16, 8)) {
                    Text(fact.label)
                        .fontWeight(.semibold)
                        .frame(width: s.px(380, 150), alignment: .leading)
                    Text(fact.value).foregroundStyle(Theme.Palette.muted)
                }
                .textFont(s.text(Theme.typeTV.body, 15))
                .accessibilityElement(children: .combine)
            }
        }
    }

    /// The book a title is based on, as a plain cover; its title and author are in the card's words too.
    private func coverBox(_ cover: DeckCover) -> some View {
        let shape = UnevenRoundedRectangle(
            topLeadingRadius: s.px(6, 3), bottomLeadingRadius: s.px(6, 3), bottomTrailingRadius: s.px(14, 7),
            topTrailingRadius: s.px(14, 7), style: .continuous)
        return VStack(alignment: .leading, spacing: 0) {
            Text(cover.title).textFont(s.px(36, 13), weight: .bold, relativeTo: .title)
            Spacer(minLength: 0)
            if let author = cover.author {
                Text(author).textFont(s.px(22, 10), weight: .medium).foregroundStyle(Color(red: 0.282, green: 0.282, blue: 0.290))
            }
        }
        .foregroundStyle(Color(red: 0.110, green: 0.110, blue: 0.118))
        .padding(s.px(30, 11))
        .frame(width: s.px(330, 120), height: s.px(495, 180), alignment: .topLeading)
        .background {
            shape.fill(Color(red: 0.914, green: 0.894, blue: 0.847))
                // The spine's shadow.
                .overlay(alignment: .leading) { Rectangle().fill(.black.opacity(0.12)).frame(width: s.px(10, 4)) }
                .clipShape(shape)
                .shadow(color: .black.opacity(0.5), radius: s.px(30, 12), y: s.px(30, 12))
        }
        .accessibilityHidden(true)
    }
}

/// The core's map: land as its integer rings, the filming place as a larger dot with a halo, the release places with
/// their labels and the dashed route through them. Its places are named in the card's words too.
private struct DeckMapView: View {
    let map: DeckMap
    let s: DeckSizes

    var body: some View {
        Canvas { context, size in
            let k = map.w > 0 ? size.width / CGFloat(map.w) : 0
            let at = { (p: DeckPoint) in CGPoint(x: CGFloat(p.x - map.x) * k, y: CGFloat(p.y - map.y) * k) }
            let land = DeckRules.land(map, width: size.width)
            context.fill(land, with: .color(.white.opacity(0.1)))
            context.stroke(land, with: .color(.white.opacity(0.22)), lineWidth: 1)
            let route = DeckRules.route(map).map(at)
            if route.count > 1 {
                var path = Path()
                path.addLines(route)
                context.stroke(path, with: .color(.white.opacity(0.45)), style: StrokeStyle(lineWidth: 1.5, dash: [5, 5]))
            }
            for point in map.points {
                let c = at(point)
                let dot = { (r: CGFloat) in Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r)) }
                if point.main { context.fill(dot(s.px(14, 8)), with: .color(.white.opacity(0.18))) }
                context.fill(dot(point.main ? s.px(7, 4) : s.px(5, 3)), with: .color(point.main ? .white : .white.opacity(0.7)))
                if let label = point.label {
                    // `text` keeps it at the caption size at least.
                    let text = Text(verbatim: label).font(.system(size: s.text(25, 13), weight: .semibold)).foregroundStyle(Theme.Palette.text)
                    context.draw(text, at: CGPoint(x: c.x + s.px(14, 8), y: c.y - s.px(12, 7)), anchor: .bottomLeading)
                }
            }
        }
        .aspectRatio(CGFloat(max(map.w, 1)) / CGFloat(max(map.h, 1)), contentMode: .fit)
        .background(.black.opacity(0.35))
        .clipShape(RoundedRectangle(cornerRadius: s.px(Theme.Radius.card, 10), style: .continuous))
        .accessibilityHidden(true)
    }
}
