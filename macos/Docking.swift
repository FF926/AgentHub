import AppKit
import SwiftUI

extension StripMetrics {
    static let dial: CGFloat = 44
    static let inset: CGFloat = 10
    static let labelGap: CGFloat = 4
    static let captionGap: CGFloat = 2
    static let captionHeight: CGFloat = 12
    static let maximumBodyWidth: CGFloat = 840

    static func spacing(vertical: Bool) -> CGFloat { vertical ? 9 : 11 }

    var notchWidths: [CGFloat] { slots.map(\.cameraWidth) }

    struct Fit {
        let size: CGSize
        let labelLimit: CGFloat
        let scale: CGFloat
    }

    func size(for form: ShellForm, limit: CGFloat = .infinity) -> CGSize {
        fit(for: form, limit: limit).size
    }

    /// Reserve one empty ring, both insets and any concave ears. Shorten
    /// the longest labels first, preserving full-size buttons and spacing.
    func fit(for form: ShellForm, limit: CGFloat = .infinity) -> Fit {
        let vertical = form.isVertical
        let gaps = CGFloat(max(0, slots.count - 1)) * Self.spacing(vertical: vertical)
        let icons = CGFloat(max(1, slots.count)) * Self.dial
        let margin = 2 * (Self.inset + form.shoulder)
        let available = vertical ? limit : min(limit, Self.maximumBodyWidth + 2 * form.shoulder)
        let room = max(0, available - margin)
        let base = icons + gaps
        let budget = max(0, room - base)
        let spans = slots.map { $0.extraLength(vertical: vertical) }.filter { $0 > 0 }.sorted()
        var cap = CGFloat.infinity
        var labels = CGFloat.zero
        for (index, span) in spans.enumerated() {
            let share = (budget - labels) / CGFloat(spans.count - index)
            if span > share {
                cap = vertical ? 0 : share - Self.labelGap
                if cap < 12 { cap = 0; labels = 0 }
                else { labels = budget }
                break
            }
            labels += span
        }
        let length = min(available, base + labels + margin)
        let size = vertical ? CGSize(width: 64, height: length) : CGSize(width: length, height: 62)
        return Fit(size: size, labelLimit: cap, scale: min(1, room / base))
    }
}

extension StripMetrics.Slot {
    static var font: NSFont { .monospacedDigitSystemFont(ofSize: 11, weight: .semibold) }

    var labelWidth: CGFloat {
        guard let value else { return 0 }
        let measured = (value as NSString).size(withAttributes: [.font: Self.font]).width
        return min(84, ceil(measured))
    }
    func extraLength(vertical: Bool) -> CGFloat {
        guard value != nil else { return 0 }
        return vertical ? StripMetrics.captionGap + StripMetrics.captionHeight : StripMetrics.labelGap + labelWidth
    }
    var cameraWidth: CGFloat {
        let icon: CGFloat = row == nil && value == nil ? 30 : 34
        return icon + extraLength(vertical: false)
    }
}

/// The two auxiliary screen rectangles live in the top band beside the
/// camera. Use their *widths*, not global coordinates from another display.
struct TopBand: Equatable {
    let lens: CGFloat
    let center: CGFloat
    let gap: CGFloat
    let height: CGFloat
    let leftWing, rightWing: CGFloat
    let split: Int
    let slots: [CGFloat]
    var width: CGFloat { leftWing + gap + rightWing }

    init(frame: CGRect, safeTop: CGFloat, leftWidth: CGFloat?, rightWidth: CGFloat?,
         meters: [CGFloat]) {
        let w = frame.width
        let left = leftWidth ?? 0, right = rightWidth ?? 0
        let camera = w - left - right
        let measured = left > 0 && right > 0 && camera > 0 && camera < w * 0.55
        let hardware = safeTop > 0 || measured
        // If AppKit temporarily omits either area during a display change,
        // keep a conservative, empty center until both metrics return.
        let reserve = measured ? camera : (hardware ? min(248, w * 0.38) : 0)
        let cameraCenter = measured ? frame.minX + left + camera / 2 : frame.midX
        gap = reserve > 0 ? ceil(reserve) + 12 : 4
        height = safeTop > 0 ? safeTop : 38
        let room = max(0, floor(min(cameraCenter - frame.minX, frame.maxX - cameraCenter) - gap / 2))
        // Split by occupied width, not by provider count. A provider with
        // no reading still needs only its icon even when numbers are on.
        // No activity title in the camera band. A session owns exactly
        // one clickable ring. Reserve a neutral dial if there is no account.
        func fit(_ widths: [CGFloat]) -> (Int, CGFloat, CGFloat) {
            var a: CGFloat = widths.isEmpty ? min(48, room) : min(16, room)
            var b = widths.reduce(min(16, room)) { $0 + 4 + $1 }
            var best = (0, a, b)
            for (index, item) in widths.enumerated() {
                a += item + 4
                b -= item + 4
                if max(a, b) <= max(best.1, best.2) { best = (index + 1, a, b) }
            }
            return best
        }
        var widths = meters
        var best = fit(widths)
        if max(best.1, best.2) > room, !meters.isEmpty {
            // Preserve both edges of an off-centre lens on small displays.
            // Drop labels before scaling icons, then fit the fuller wing.
            let perWing = CGFloat((meters.count + 1) / 2)
            let width = min(30, max(0, floor((room - 16) / perWing) - 4))
            widths = Array(repeating: width, count: meters.count)
            best = fit(widths)
        }
        slots = widths
        split = best.0
        leftWing = min(room, best.1)
        rightWing = min(room, best.2)
        // The empty gap, not the bounding box, is centered on the lens.
        // An odd number of meters never needs a matching empty slot.
        lens = cameraCenter
        center = hardware ? cameraCenter + (rightWing - leftWing) / 2 : frame.midX
    }

    // A details page and the list both collapse to the full meter row.
    // Switching pages must not move the compact endpoint or its hit area.
    @MainActor init(screen: NSScreen, strip: StripMetrics) {
        self.init(frame: screen.frame, safeTop: screen.safeAreaInsets.top,
                  leftWidth: screen.auxiliaryTopLeftArea?.width,
                  rightWidth: screen.auxiliaryTopRightArea?.width,
                  meters: strip.notchWidths)
    }

    // AppKit supplies the safe area, not a camera mask. Derive a small
    // concave shoulder and a wider lower corner from the actual band height.
    // Only the lower corners grow as the panel opens.
    static func shoulder(_ height: CGFloat) -> CGFloat {
        min(8, max(5, height * 0.1875))
    }

    // Keep the dial circular, including on a 24pt menu bar. Scale each
    // slot separately so neither wing moves towards the camera.
    func slotScale(width: CGFloat) -> CGFloat {
        min(1, max(0, height - 2) / 34, width / 34)
    }
    /// Camera alignment is absolute on the screen. A popup clamped to a
    /// display edge can have two different usable widths above its content.
    func expandedWings(in popup: CGRect) -> (left: CGRect, right: CGRect)? {
        guard gap > 4 else { return nil }
        let center = lens - popup.minX
        let margin = Self.shoulder(height) + 20
        let end = floor(center - gap / 2) - 6
        let start = ceil(center + gap / 2) + 6
        return (
            CGRect(x: margin, y: 0, width: max(0, end - margin), height: height),
            CGRect(x: start, y: 0, width: max(0, popup.width - start - margin), height: height)
        )
    }
    static func contour(height: CGFloat, expansion: CGFloat = 0, bow: CGFloat = 0) -> FluidShellShape {
        let lower = min(12, height * 0.30)
        return FluidShellShape(form: .notch, earR: shoulder(height),
                               cornerR: lower + (22 - lower) * expansion, meniscusBow: bow)
    }

    func layout(in screen: CGRect, card: CGSize?, scale: CGFloat) -> HUDLayout {
        var strip = HUDLayout.horizontal(in: screen, anchor: CGPoint(x: center, y: screen.maxY),
                                         size: CGSize(width: width, height: height),
                                         card: nil, scale: scale)
        strip.notched = true
        guard let card else { return strip }
        // One shell reaches the display edge. The camera band is part of its
        // fill, but outside the content area. Reserve both concave shoulders
        // inside the transparent window so the rim cannot get cut off.
        let halfStrip = max(lens - strip.bar.minX, strip.bar.maxX - lens)
        let outer = max(card.width + Self.shoulder(strip.bar.height) * 2, 2 * halfStrip)
        let w = min(screen.width, HUDLayout.snap(outer, scale))
        let h = min(screen.height, strip.bar.height + HUDLayout.snap(card.height, scale))
        let x = max(screen.minX, min(HUDLayout.snap(lens - w / 2, scale), screen.maxX - w))
        let shell = CGRect(x: x, y: screen.maxY - h, width: w, height: h)
        return HUDLayout(bar: strip.bar, card: shell, notched: true)
    }
}

/// AppKit screen coordinates. Snap the strip and popup independently before
/// computing their union. Rounding a shared frame and then centering its
/// children again in SwiftUI can shift the camera gap by one physical pixel.
struct HUDLayout: Equatable {
    let bar: CGRect
    let card: CGRect?
    var notched = false
    var joinedNotch: Bool { notched && card?.maxY == bar.maxY }
    var notchOrigin: CGRect? {
        guard joinedNotch, let card else { return nil }
        return bar.offsetBy(dx: -card.minX, dy: -bar.minY)
    }
    // A docked or floating HUD morphs the compact strip into a single
    // panel, just as the camera housing does. Coordinates are SwiftUI-local.
    var edgeForm: ShellForm? = nil
    var stripOrigin: CGRect? {
        guard edgeForm != nil, let card else { return nil }
        return CGRect(x: bar.minX - card.minX, y: card.maxY - bar.maxY, width: bar.width, height: bar.height)
    }
    // Keep the native window steady during the glide. Transparent space
    // outside the current silhouette is excluded from pointer hit testing.
    var reservedFrame: CGRect? = nil
    var frame: CGRect {
        let target = card.map { bar.union($0) } ?? bar
        return reservedFrame.map { target.union($0) } ?? target
    }

    func local(_ rect: CGRect) -> CGRect {
        CGRect(x: rect.minX - frame.minX, y: frame.maxY - rect.maxY,
               width: rect.width, height: rect.height)
    }

    // Use the painted contour for both SwiftUI hover and AppKit outside
    // clicks. The transparent space beside a shoulder belongs to the desktop.
    func hitPath(expanded: Bool) -> Path {
        if expanded, let card, let notchOrigin {
            return PanelReveal(placement: .top, progress: 1, notch: notchOrigin).path(in: local(card))
        }
        if let form = edgeForm {
            var shape = form.stripShell
            if expanded, let card {
                shape.cornerR = 24
                return shape.path(in: form.bodyRect(in: local(card)))
            }
            return shape.path(in: form.bodyRect(in: local(bar)))
        }
        var path = notched ? TopSilhouette().path(in: local(bar)) : Path(local(bar))
        if expanded, let card { path.addRect(local(card)) }
        return path
    }

    func contains(_ point: CGPoint, expanded: Bool = true) -> Bool {
        if !notched && edgeForm == nil { return bar.contains(point) || (expanded && card?.contains(point) == true) }
        return hitPath(expanded: expanded).contains(CGPoint(x: point.x - frame.minX, y: frame.maxY - point.y))
    }

    /// Compute both endpoints at the saved anchor. A long labelled row may
    /// exceed the card width, and a floating card can clamp before its strip.
    static func docked(in area: CGRect, form: ShellForm, center: CGPoint,
                       strip: StripMetrics, card: CGSize?, scale: CGFloat) -> Self {
        let safe = form == .freeFloat ? floatingArea(in: area) : area
        let length = form.isVertical ? safe.height : safe.width
        func position(_ bounds: CGSize) -> CGRect {
            let size = CGSize(width: min(bounds.width, safe.width), height: min(bounds.height, safe.height))
            switch form {
            case .left, .right:
                return vertical(in: area, right: form == .right, size: size, card: nil, scale: scale).bar
            case .bottom:
                return bottom(in: area, anchorX: area.midX, size: size, card: nil, scale: scale).bar
            case .freeFloat:
                return freeFloating(in: area, center: center, size: size, card: nil, scale: scale).bar
            case .notch, .topFloat:
                let anchor = CGPoint(x: area.midX, y: area.maxY - (form == .notch ? 0 : 20))
                return horizontal(in: area, anchor: anchor, size: size, card: nil, scale: scale).bar
            }
        }
        let bar = position(strip.size(for: form, limit: length))
        return Self(bar: bar, card: card.map { position(form.outerSize(for: $0)) }, edgeForm: form)
    }

    fileprivate static func snap(_ value: CGFloat, _ scale: CGFloat) -> CGFloat {
        // Tie toward +infinity on both sides of a display's global origin.
        floor(value * scale + 0.5) / scale
    }

    static func horizontal(in area: CGRect, anchor: CGPoint, size: CGSize,
                           card: CGSize?, scale: CGFloat) -> Self {
        func origin(_ center: CGFloat, _ width: CGFloat) -> CGFloat {
            max(area.minX, min(snap(center - width / 2, scale), area.maxX - width))
        }
        let width = snap(size.width, scale), height = snap(size.height, scale)
        let x = origin(anchor.x, width)
        let top = max(area.minY + height, min(area.maxY, snap(anchor.y, scale)))
        var bar = CGRect(x: x, y: top - height, width: width, height: height)
        guard let card else { return Self(bar: bar, card: nil) }
        let w = snap(card.width, scale), h = snap(card.height, scale)
        let extra = h + 4
        bar.origin.y = max(bar.minY, area.minY + extra)
        let popup = CGRect(x: origin(anchor.x, w),
                           y: bar.minY - extra, width: w, height: h)
        return Self(bar: bar, card: popup)
    }

    static func vertical(in area: CGRect, right: Bool, size: CGSize,
                         card: CGSize?, scale: CGFloat) -> Self {
        let bar = aligned(EdgeDock.rail(in: area, right: right, width: size.width, height: size.height),
                          scale: scale)
        guard let card else { return Self(bar: bar, card: nil) }
        let w = snap(card.width, scale), h = snap(card.height, scale)
        let popup = CGRect(x: right ? bar.minX - 6 - w : bar.maxX + 6,
                           y: snap(area.midY - h / 2, scale), width: w, height: h)
        return Self(bar: bar, card: popup)
    }

    static func bottom(in area: CGRect, anchorX: CGFloat, size: CGSize,
                       card: CGSize?, scale: CGFloat) -> Self {
        func origin(_ center: CGFloat, _ width: CGFloat) -> CGFloat {
            max(area.minX, min(snap(center - width / 2, scale), area.maxX - width))
        }
        let width = snap(size.width, scale), height = snap(size.height, scale)
        let bar = CGRect(x: origin(anchorX, width), y: snap(area.minY, scale), width: width, height: height)
        guard let card else { return Self(bar: bar, card: nil) }
        let w = snap(card.width, scale), h = snap(card.height, scale)
        let popup = CGRect(x: origin(anchorX, w), y: min(area.maxY - h, bar.maxY + 4), width: w, height: h)
        return Self(bar: bar, card: popup)
    }

    private static func floatingArea(in area: CGRect) -> CGRect {
        area.insetBy(dx: min(16, area.width * 0.1), dy: min(16, area.height * 0.1))
    }

    // Ring order runs top-to-bottom on a rail and left-to-right in a row.
    // Record the grab before dragging, while the old orientation is valid.
    func railGrip(at point: CGPoint) -> CGFloat? {
        guard card == nil, let form = edgeForm, form.isVertical else { return nil }
        let body = form.bodyRect(in: bar)
        return min(1, max(0, (body.maxY - point.y) / max(1, body.height)))
    }

    static func detachedCenter(grip: CGFloat, cursor: CGPoint, in area: CGRect,
                               strip: StripMetrics, scale: CGFloat) -> CGPoint {
        let width = strip.size(for: .freeFloat, limit: floatingArea(in: area).width).width
        let center = CGPoint(x: cursor.x + (0.5 - grip) * width, y: cursor.y)
        let fitted = docked(in: area, form: .freeFloat, center: center, strip: strip, card: nil, scale: scale)
        return CGPoint(x: fitted.bar.midX, y: fitted.bar.midY)
    }

    /// Free Floating non-edge anchor: clamps safely inside screen margins and positions
    /// expanded card symmetrically around the anchor center.
    static func freeFloating(in area: CGRect, center: CGPoint, size: CGSize,
                             card: CGSize?, scale: CGFloat) -> Self {
        let safe = floatingArea(in: area)
        func clampX(_ cx: CGFloat, _ w: CGFloat) -> CGFloat {
            max(safe.minX, min(snap(cx - w / 2, scale), safe.maxX - w))
        }
        let bw = snap(size.width, scale), bh = snap(size.height, scale)
        let cx = max(safe.minX + bw / 2, min(safe.maxX - bw / 2, center.x))
        let cy = max(safe.minY + bh / 2, min(safe.maxY - bh / 2, center.y))
        let bar = CGRect(x: clampX(cx, bw), y: snap(cy - bh / 2, scale), width: bw, height: bh)
        guard let card else { return Self(bar: bar, card: nil) }
        // Flip an auxiliary card above the strip near the bottom edge.
        let cw = snap(card.width, scale), ch = snap(card.height, scale)
        let below = bar.minY - 4 - ch
        let y = below >= safe.minY ? below : min(safe.maxY - ch, bar.maxY + 4)
        let popup = CGRect(x: clampX(cx, cw), y: y, width: cw, height: ch)
        return Self(bar: bar, card: popup)
    }
}

enum EdgeDock {
    static func snap(cursor: CGPoint, in area: CGRect) -> Placement {
        let distances: [(Placement, CGFloat)] = [
            (.left, cursor.x - area.minX),
            (.right, area.maxX - cursor.x),
            (.top, area.maxY - cursor.y),
            (.bottom, cursor.y - area.minY),
        ]
        guard let (side, distance) = distances.min(by: { $0.1 < $1.1 }),
              distance <= 42 else { return .floating }
        return side
    }

    static func rail(in area: CGRect, right: Bool, width: CGFloat, height: CGFloat) -> CGRect {
        CGRect(x: right ? area.maxX-width : area.minX, y: area.midY-height/2, width: width, height: height)
    }
}

/// Concave top-notch silhouette matching native MacBook Pro hardware notch curvature.
struct TopSilhouette: Shape {
    func path(in r: CGRect) -> Path {
        let shell = TopBand.contour(height: r.height)
        return shell.path(in: r.insetBy(dx: shell.earR, dy: 0))
    }
}

@MainActor
struct NotchStrip: View {
    @ObservedObject var hub: HubState
    let band: TopBand

    private func slot<Content: View>(width: CGFloat, @ViewBuilder content: () -> Content) -> some View {
        content()
            .fixedSize()
            .scaleEffect(band.slotScale(width: width))
            .frame(width: width, height: band.height)
            .clipped()
    }

    private func buttons(_ items: ArraySlice<StripMetrics.Slot>, quotaOnly: Bool) -> some View {
        ForEach(items) { item in
            let index = items.firstIndex { $0.id == item.id } ?? 0
            let width = band.slots.indices.contains(index) ? band.slots[index] : item.cameraWidth
            slot(width: width) {
                StripButton(hub: hub, slot: item, quotaOnly: quotaOnly, cameraWidth: width)
            }
        }
    }

    var body: some View {
        let metrics = hub.strip
        return HStack(spacing: 0) {
            HStack(spacing: 4) {
                if metrics.slots.isEmpty {
                    slot(width: min(32, band.leftWing)) { EmptyMeter(hub: hub, compact: true) }
                } else {
                    buttons(metrics.slots.prefix(band.split), quotaOnly: metrics.quotaOnly)
                }
            }
            .padding(.leading, 16).frame(width: band.leftWing, alignment: .trailing).clipped()
            Color.clear.frame(width: band.gap).allowsHitTesting(false)
            HStack(spacing: 4) {
                buttons(metrics.slots.dropFirst(band.split), quotaOnly: metrics.quotaOnly)
            }
            .padding(.trailing, 16).frame(width: band.rightWing, alignment: .leading).clipped()
        }
        .frame(width: band.width,height: band.height)
        .foregroundColor(Color(rgb: 0xF5F7FA))
        .environment(\.colorScheme, .dark)
        .clipShape(TopSilhouette())
        .contentShape(TopSilhouette())
    }
}

/// Only the settled, joined shell paints these non-interactive readouts.
/// Keep the hardware gap empty even for long names and localized quota labels.
@MainActor
struct ExpandedBand: View {
    @ObservedObject var hub: HubState
    let band: TopBand
    let popup: CGRect

    private struct Metric {
        let symbol: String?
        let text: String
        let color: Color
        let percent: Int?
        init(_ symbol: String, _ text: String, _ color: Color) {
            self.symbol = symbol
            self.text = text
            self.color = color
            percent = nil
        }
        init(meter: AgentInfo?, showValue: Bool = true, showAgent: Bool = true) {
            let value = meter?.leading
            symbol = nil
            percent = value?.percent
            color = readingTint(value)
            let name = showAgent ? meter?.agent : nil
            if let meter, let value, showValue {
                let period = meter.primary == value ? meter.shortCaption : meter.longCaption
                text = [name, "\(period) 余 \(value.text)"].compactMap { $0 }.joined(separator: " ")
            } else {
                text = name ?? "额度"
            }
        }
    }

    private func metrics() -> (left: [Metric], right: [Metric]) {
        switch hub.page {
        case .detail(let key), .interaction(let key):
            if let row = hub.snapshot.find(key) {
                let project = row.project.prefix(160).split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
                let left = Metric("folder.fill", project.isEmpty ? row.agent : project, .sky)
                var right = [Metric]()
                let agent = hub.account(for: row)
                if agent.leading != nil {
                    right.append(Metric(meter: agent, showAgent: false))
                }
                if let duration = row.turnDuration {
                    right.append(Metric("timer", duration, .dim))
                } else if let part = row.questionIndex, let count = row.questionCount,
                          count > 1, (1...count).contains(part) {
                    right.append(Metric("questionmark.bubble.fill", "\(part)/\(count)", row.tint))
                } else if row.total > 0, row.step > 0, row.step <= row.total {
                    right.append(Metric("list.number", "\(row.step)/\(row.total)", .sky))
                } else if let price = row.reportedCost {
                    right.append(Metric("dollarsign.circle", price, .dim))
                }
                if right.isEmpty { right.append(Metric("cpu", row.agent, row.agentTint)) }
                return ([left], right)
            }
        default: break
        }
        let rows = hub.page == .list ? hub.scopedRows : hub.snapshot.sorted
        let active = rows.filter(\.showsActivity).count
        let pending = rows.filter(\.pending).count
        let unread = rows.filter { hub.unread.contains($0.key) }.count
        var left = [Metric("square.grid.2x2.fill", "会话 \(rows.count)", .dim)]
        if active > 0 { left.append(Metric("waveform", "活跃 \(active)", .actionBlue)) }
        var right = [Metric]()
        if pending > 0 { right.append(Metric("tray.full.fill", "待回应 \(pending)", .honey)) }
        if unread > 0 { right.append(Metric("envelope.fill", "未读 \(unread)", AgentVisualState.unread.palette.color)) }
        if right.isEmpty {
            let scope = hub.page == .list ? hub.scope : nil
            let meters = hub.snapshot.idleMeters.filter { scope == nil || $0.agent == scope }
            right = meters.prefix(2).map { Metric(meter: $0, showValue: hub.snapshot.options.showUsage) }
            if right.isEmpty { right.append(Metric(meter: nil)) }
        }
        return (left, right)
    }

    private func label(_ metric: Metric) -> some View {
        HStack(spacing: 6) {
            if let symbol = metric.symbol {
                Image(systemName: symbol).foregroundColor(metric.color).accessibilityHidden(true)
            } else {
                WatchDialRing(percent: metric.percent).frame(width: 16, height: 16).accessibilityHidden(true)
            }
            Text(verbatim: metric.text).lineLimit(1).truncationMode(.middle)
        }
        .accessibilityElement(children: .combine)
    }

    private func wing(_ values: [Metric], in area: CGRect, alignment: Alignment) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 17) {
                ForEach(values.indices, id: \.self) { i in label(values[i]) }
            }.fixedSize()
            if let first = values.first { label(first) }
        }
        .frame(width: area.width, height: area.height, alignment: alignment)
        .clipped()
        .offset(x: area.minX)
    }

    var body: some View {
        if let wings = band.expandedWings(in: popup) {
            let values = metrics()
            ZStack(alignment: .topLeading) {
                if wings.left.width >= 48 { wing(values.left, in: wings.left, alignment: .leading) }
                if wings.right.width >= 48 { wing(values.right, in: wings.right, alignment: .trailing) }
            }
            .frame(width: popup.width, height: band.height, alignment: .topLeading)
            .font(.system(size: 12, weight: .medium)).monospacedDigit()
            .foregroundColor(Color(rgb: 0xD9DCE3))
            .environment(\.colorScheme, .dark)
            .allowsHitTesting(false)
            .transition(.identity)
        }
    }
}

@MainActor
enum DockChecks {
    private static func checkPixels(_ band: TopBand, in screen: CGRect, lens: CGFloat?) throws {
        let fail = HubClient.Failure(message: "刘海或卡片在显示、收起时脱离像素锚点。")
        let cards = [CGSize(width: 276, height: 30), CGSize(width: 560, height: 510),
                     CGSize(width: 561, height: 469), CGSize(width: 478 * 1.05, height: 510 * 1.05)]
        for scale: CGFloat in [1, 2] {
            let resting = band.layout(in: screen, card: nil, scale: scale)
            guard resting.frame == resting.bar, resting.bar.maxY == screen.maxY,
                  abs(resting.bar.midX - band.center) <= 0.5 / scale else { throw fail }
            for size in cards {
                let joined = band.layout(in: screen, card: size, scale: scale)
                guard let shell = joined.card, let origin = joined.notchOrigin,
                      joined.bar == resting.bar, screen.contains(joined.frame),
                      shell.maxY == screen.maxY, origin.minY == 0, origin.height == resting.bar.height,
                      shell.height == resting.bar.height + HUDLayout.snap(size.height, scale),
                      abs(shell.midX - band.lens) <= 0.5 / scale,
                      aligned(joined.frame, scale: scale) == joined.frame,
                      joined.contains(CGPoint(x: band.lens, y: resting.bar.minY - 2)),
                      !joined.contains(CGPoint(x: shell.minX + 3, y: shell.midY)),
                      !joined.contains(CGPoint(x: shell.maxX - 3, y: shell.midY)),
                      joined.contains(CGPoint(x: band.lens, y: resting.bar.midY), expanded: false),
                      !joined.contains(CGPoint(x: resting.bar.minX + 4, y: resting.bar.midY), expanded: false),
                      !joined.contains(CGPoint(x: resting.bar.maxX - 4, y: resting.bar.midY), expanded: false),
                      !resting.contains(CGPoint(x: resting.bar.minX + 4, y: resting.bar.midY)) else { throw fail }
                let bounds = CGRect(origin: .zero, size: shell.size)
                for progress: CGFloat in [0, 0.25, 0.5, 0.75, 1] {
                    let clip = PanelReveal(placement: .top, progress: progress,
                                           crossProgress: progress, notch: origin)
                    let area = clip.visible(in: bounds)
                    guard area.minY == 0, area.height >= origin.height,
                          clip.shell(in: area).form == .notch,
                          clip.shell(in: area).earR == TopBand.shoulder(origin.height),
                          clip.shell(in: area).cornerR == TopBand.contour(height: origin.height, expansion: progress).cornerR,
                          clip.path(in: bounds).contains(CGPoint(x: band.lens - shell.minX, y: 1))
                    else { throw fail }
                    if progress == 0, area != origin.insetBy(dx: TopBand.shoulder(origin.height), dy: 0) { throw fail }
                    if progress == 1, area != bounds.insetBy(dx: TopBand.shoulder(origin.height), dy: 0) { throw fail }
                }
                let local = joined.local(joined.bar)
                let leading = joined.frame.minX + local.minX + band.leftWing
                guard local.minY == 0, leading == resting.bar.minX + band.leftWing else { throw fail }
                if let lens, abs(leading + band.gap / 2 - lens) > 0.5 / scale { throw fail }
            }
        }
    }

    static func run(_ hub: HubState, panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "顶部灵动岛或侧边吸附位置不正确。")
        let probe = FloatingPanel(name: "Drag check")
        let handle = DragSurface.Handle(frame: probe.frame)
        probe.contentView = handle
        var drops = 0
        probe.beginDrag(start: .zero, origin: probe.frame.origin) { drops += 1 }
        probe.contentView = nil
        guard probe.draggingHUD, handle.window == nil else { throw fail }
        probe.endDrag()
        probe.endDrag()
        guard !probe.draggingHUD, drops == 1 else { throw fail }
        probe.beginDrag(start: .zero, origin: probe.frame.origin) { drops += 1 }
        probe.endDrag(cancelled: true)
        guard !probe.draggingHUD, drops == 1 else { throw fail }
        // Non-centered camera on an external screen with a negative desktop
        // origin, and a panel wide enough to be clamped to that screen.
        let edgeScreen = CGRect(x: -1000, y: 40, width: 1000, height: 800)
        let asymmetric = TopBand(frame: edgeScreen, safeTop: 37, leftWidth: 245, rightWidth: 555, meters: [30])
        let wide = asymmetric.layout(in: edgeScreen, card: CGSize(width: 880, height: 510), scale: 2)
        let plain = TopBand(frame: edgeScreen, safeTop: 0, leftWidth: nil, rightWidth: nil, meters: [])
        guard let popup = wide.card, let wings = asymmetric.expandedWings(in: popup),
              wings.left.width < wings.right.width, plain.expandedWings(in: popup) == nil,
              popup.minX + wings.left.maxX < asymmetric.lens - asymmetric.gap / 2,
              popup.minX + wings.right.minX > asymmetric.lens + asymmetric.gap / 2 else { throw fail }
        let narrow = TopBand(frame: edgeScreen, safeTop: 32, leftWidth: 74, rightWidth: 726,
                             meters: Array(repeating: 104, count: 6))
        let fitted = narrow.layout(in: edgeScreen, card: nil, scale: 2)
        guard edgeScreen.contains(fitted.bar), narrow.slots.count == 6, narrow.split == 3,
              narrow.slots.allSatisfy({ $0 > 0 && $0 < 30 }),
              fitted.bar.minX + narrow.leftWing + narrow.gap / 2 == narrow.lens else { throw fail }
        for screen in [CGRect(x: 0,y: 0,width: 1512,height: 982),
                       CGRect(x: -1728,y: 90,width: 1728,height: 1117),
                       CGRect(x: -683,y: -143,width: 1365,height: 901)] {
            for gap: CGFloat in [0, 180, 193, 226] {
                let left = (screen.width - gap) / 2 - 3
                let right = screen.width - left - gap
                let lens: CGFloat? = gap > 0 ? screen.minX + left + gap / 2 : nil
                let samples: [[CGFloat]] = [[], [30], [30,30], [30,30,30], [30,30,30,30], [73,30,88,30], [73,30,88,30,73], [88,88,88,88,88,88]]
                var last: CGFloat = 0
                for meters in samples {
                    let band = TopBand(frame: screen, safeTop: gap > 0 ? 36 : 0,
                                       leftWidth: gap > 0 ? left : nil, rightWidth: gap > 0 ? right : nil,
                                       meters: meters)
                    guard band.slots == meters, band.width > last,
                          band.width == band.gap + meters.reduce(CGFloat(meters.isEmpty ? 64 : 32), { $0 + $1 + 4 }),
                          meters.count != 1 || (band.split == 1 && band.rightWing == 16)
                    else { throw fail }
                    last = band.width
                    guard band.height == (gap > 0 ? 36 : 38) else { throw fail }
                    try checkPixels(band, in: screen, lens: lens)
                }
                if gap > 0 {
                    for height: CGFloat in [24, 32, 37, 44] {
                        let active = TopBand(frame: screen, safeTop: height, leftWidth: left, rightWidth: right,
                                             meters: [73, 30, 88])
                        let scale = active.slotScale(width: 34)
                        guard scale > 0, scale <= 1, scale * 34 <= height - 1,
                              active.slotScale(width: 30) * 34 <= 30.01 else { throw fail }
                        try checkPixels(active, in: screen, lens: lens)
                    }
                }
            }
            let safe = screen.insetBy(dx: 0, dy: 30)
            for scale: CGFloat in [1, 2] {
                // The return target must be identical before and after the
                // card opens, even at a clamped floating anchor.
                let metrics = hub.strip
                let anchor = CGPoint(x: safe.minX + 10, y: safe.maxY - 10)
                for form: ShellForm in [.notch, .topFloat, .left, .right, .bottom, .freeFloat] {
                    let closed = HUDLayout.docked(in: safe, form: form, center: anchor, strip: metrics,
                                                  card: nil, scale: scale)
                    let layout = HUDLayout.docked(in: safe, form: form, center: anchor, strip: metrics,
                                                  card: CGSize(width: 420, height: 480), scale: scale)
                    let bar = layout.bar
                    let point = CGPoint(x: bar.midX, y: bar.midY)
                    guard let card = layout.card, closed.bar == bar, bar.size == metrics.size(for: form),
                          safe.contains(layout.frame), closed.contains(point), layout.contains(point, expanded: false),
                          !closed.contains(CGPoint(x: bar.minX + 1, y: bar.minY + 1))
                    else { throw fail }
                    if form.isVertical {
                        let body = form.bodyRect(in: bar)
                        for fraction: CGFloat in [0.15, 0.85] {
                            let grab = CGPoint(x: bar.midX, y: body.maxY - body.height * fraction)
                            guard let grip = closed.railGrip(at: grab), abs(grip - fraction) < 0.001,
                                  layout.railGrip(at: grab) == nil else { throw fail }
                            for x in [safe.minX + 44, safe.midX, safe.maxX - 44] {
                                let cursor = CGPoint(x: x, y: safe.midY)
                                let center = HUDLayout.detachedCenter(grip: grip, cursor: cursor, in: safe,
                                                                     strip: metrics, scale: scale)
                                let row = HUDLayout.docked(in: safe, form: .freeFloat, center: center,
                                                           strip: metrics, card: nil, scale: scale)
                                guard safe.contains(row.bar), row.contains(cursor),
                                      abs(row.bar.midY - cursor.y) <= 0.5 else { throw fail }
                                if x == safe.midX, abs(row.bar.minX + grip * row.bar.width - x) > 0.5 {
                                    throw fail
                                }
                            }
                        }
                    }
                    switch form {
                    case .notch: guard bar.maxY == safe.maxY else { throw fail }
                    case .topFloat: guard bar.maxY == safe.maxY - 20 else { throw fail }
                    case .bottom: guard bar.minY == safe.minY else { throw fail }
                    case .left: guard bar.minX == safe.minX else { throw fail }
                    case .right: guard bar.maxX == safe.maxX else { throw fail }
                    case .freeFloat:
                        guard bar.minX == safe.minX + 16, bar.maxY == safe.maxY - 16,
                              card.minX == bar.minX, card.maxY == bar.maxY else { throw fail }
                    }
                }
                let size = CGSize(width: 151, height: 52)
                let popup = CGSize(width: 503.25, height: 460.7)
                for x in [safe.minX + 20, safe.midX, safe.maxX - 20] {
                    let anchor = CGPoint(x: x, y: safe.maxY)
                    let closed = HUDLayout.horizontal(in: safe, anchor: anchor, size: size, card: nil, scale: scale)
                    let open = HUDLayout.horizontal(in: safe, anchor: anchor, size: size, card: popup, scale: scale)
                    guard closed.bar == open.bar, safe.contains(open.frame),
                          open.frame.width == open.card?.width else { throw fail }
                }
                for right in [false, true] {
                    let rail = CGSize(width: 52, height: 183)
                    let closed = HUDLayout.vertical(in: safe, right: right, size: rail, card: nil, scale: scale)
                    let open = HUDLayout.vertical(in: safe, right: right, size: rail, card: popup, scale: scale)
                    guard closed.bar == open.bar, safe.contains(open.frame) else { throw fail }
                }
            }
            for w: CGFloat in [112, 596] {
                let left = EdgeDock.rail(in: safe,right: false,width: w,height: 330)
                let right = EdgeDock.rail(in: safe,right: true,width: w,height: 330)
                guard left.minX == safe.minX, right.maxX == safe.maxX,
                      EdgeDock.snap(cursor: CGPoint(x:left.minX+20,y:left.midY),in:safe) == .left,
                      EdgeDock.snap(cursor: CGPoint(x:right.maxX-20,y:right.midY),in:safe) == .right,
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:screen.maxY),in:safe) == .top,
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:safe.minY+10),in:safe) == .bottom,
                      EdgeDock.snap(cursor: CGPoint(x:safe.midX,y:safe.midY),in:safe) == .floating
                else { throw fail }
            }
            for y in [safe.minY, safe.midY, safe.maxY] {
                let anchor = CGPoint(x: safe.midX, y: y)
                let strip = hub.strip.size(for: .freeFloat)
                let rest = HUDLayout.freeFloating(in: safe, center: anchor, size: strip, card: nil, scale: 2)
                let peek = HUDLayout.freeFloating(in: safe, center: anchor, size: strip,
                                                  card: CGSize(width: 300, height: 122), scale: 2)
                guard peek.bar == rest.bar, safe.contains(peek.frame),
                      let popup = peek.card, !popup.intersects(peek.bar) else { throw fail }
            }
            let bot = HUDLayout.bottom(in: safe, anchorX: safe.midX, size: CGSize(width: 151, height: 52),
                                       card: CGSize(width: 480, height: 320), scale: 2)
            let free = HUDLayout.freeFloating(in: safe, center: CGPoint(x: safe.midX, y: safe.midY),
                                              size: CGSize(width: 151, height: 52),
                                              card: CGSize(width: 480, height: 320), scale: 2)
            guard safe.contains(bot.frame), bot.card?.minY == bot.bar.maxY + 4,
                  safe.contains(free.frame), free.card != nil else { throw fail }
        }

        let strip = hub.strip
        let band = TopBand(frame: CGRect(x:0,y:0,width:1512,height:982), safeTop:37,
                           leftWidth:666,rightWidth:666,
                           meters:strip.notchWidths)
        guard hub.snapshot.demo, hub.strip.agents.count == 4 else { throw fail }
        let previous = hub.topBand
        defer { hub.topBand = previous }
        hub.topBand = band
        let bar = HUDHost(rootView: Bar(hub: hub).environment(\.colorScheme, .dark))
        bar.usePanelGeometry()
        if #available(macOS 13.3, *), !bar.safeAreaRegions.isEmpty { throw fail }
        panel.contentView = bar
        panel.setContentSize(NSSize(width: band.width,height: band.height))
        bar.layoutSubtreeIfNeeded()
        guard bar.bounds.width == band.width && bar.bounds.height == band.height else { throw fail }
        // This is the app's isolated demo surface, never a screen capture.
        if FeedbackChecks.useSnapshot, let file = ProcessInfo.processInfo.environment["AGENTHUB_NOTCH_PREVIEW"],
           hub.placement == .top, let rep = bar.bitmapImageRepForCachingDisplay(in: bar.bounds) {
            bar.cacheDisplay(in: bar.bounds,to: rep)
            guard let data = rep.representation(using: .png, properties: [:]) else { throw fail }
            try data.write(to: URL(fileURLWithPath: file),options: .atomic)
        }
        print("AgentHub macOS camera clearance, top-edge placement and both side docks passed")
    }
}
