import AppKit
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

extension Color {
    init(rgb value: UInt32) {
        self.init(.sRGB, red: Double((value >> 16) & 255) / 255,
                  green: Double((value >> 8) & 255) / 255, blue: Double(value & 255) / 255, opacity: 1)
    }
    /// Pure Black OLED + Pure Flat design tokens (`agenthub_motion_system.html`).
    static let shell = Color(rgb: 0x050507)
    static let card = Color(rgb: 0x0D0D12)
    static let track = Color(rgb: 0x07070B)
    static let thumb = Color(rgb: 0x1C1C26)
    static let iconWell = Color(rgb: 0x15151D)
    static let hairline = Color.white.opacity(0.09)
    static let hairlineStrong = Color.white.opacity(0.16)
    static let dim = Color(rgb: 0x9FA8B8)
    static let muted = Color(rgb: 0x858DA0)
    static let actionBlue = AgentVisualState.running.palette.color
    static let sky = Color(rgb: 0x38BDF8)
    static let honey = AgentVisualState.pending.palette.color
    static let success = AgentVisualState.done.palette.color
    static let coral = AgentVisualState.highRisk.palette.color
    static let onAccent = Color(rgb: 0x050507)
    static let quotaCritical = Color.coral
    static let quotaLow = Color.honey
}

// Only the chrome uses a short, plain-text rendering. Never change the
// original message, conversation key, editable prompt or clipboard source.
private func panelLabel(_ raw: String) -> String {
    let line = raw.prefix(512).split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
    guard line.contains("**") || line.contains("`") || line.contains("__") || line.contains("]("),
          let inline = try? AttributedString(markdown: line,
              options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) else { return line }
    let display = String(inline.characters)
    return display.isEmpty ? line : display
}

extension Session {
    fileprivate var panelTitle: String {
        if let title, !title.isEmpty, title != project {
            let label = panelLabel(title)
            if !label.isEmpty { return label }
        }
        return panelLabel(conversationTitle)
    }

    var tint: Color {
        if delivery == "unknown" || delivery == "rejected" { return .honey }
        if sendingDesktop { return .actionBlue }
        return AgentVisualState.from(session: self).palette.color
    }
    var agentTint: Color { agent.lowercased().contains("claude") ? .orange : .sky }
}

struct Chip: ButtonStyle {
    var fg: Color = .primary
    var bg: Color = Color(rgb: 0x13141C)
    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: 9, style: .continuous)
        return configuration.label
            .font(.system(size: 12, weight: .medium))
            .padding(.horizontal, 11).padding(.vertical, 6)
            .foregroundColor(fg)
            .background(bg, in: shape)
            .overlay(shape.strokeBorder(
                Color.white.opacity(configuration.isPressed ? 0.22 : 0.12),
                lineWidth: 0.9))
            .opacity(configuration.isPressed ? 0.78 : 1)
            .contentShape(Rectangle())
    }
}

@MainActor
struct Tool: View {
    let system: String
    let text: String
    var active = false
    var borderless = false
    let action: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovered = false
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 8, style: .continuous)
        return Button(action: action) {
            Image(systemName: system)
                .font(.system(size: 13, weight: .medium))
                .foregroundColor(active ? .sky : (hovered ? .primary : .dim))
                .frame(width: 28, height: 28)
                .background {
                    if !borderless {
                        shape.fill(active ? Color.sky.opacity(0.15) : (hovered ? Color.thumb : Color.card))
                            .overlay(shape.strokeBorder(
                                active ? Color.sky.opacity(0.45) : (hovered ? Color.hairlineStrong : Color.hairline),
                                lineWidth: 0.9))
                    }
                }
                .contentShape(shape)
        }
        .buttonStyle(.plain).help(text).accessibilityLabel(Text(text))
        .animation(reduceMotion ? nil : .easeOut(duration: 0.12), value: hovered)
        .onHover { hovered = $0 }
    }
}

func readingTint(_ reading: QuotaReading?) -> Color {
    guard let reading else { return .dim }
    switch reading.level {
    case .critical: return .quotaCritical
    case .low: return .quotaLow
    case .regular: return reading.percent == nil ? .sky : .success
    }
}

/// Dotless static watch-grade quota dial (`idle`, 100% static zero timer):
/// - N/A: subtle 14% white thin ring
/// - 0% depleted: 12-dash dark crimson (`#882630`) ring, zero endpoint dot
/// - 1..100%: 24 radial ticks + flat-cap (`butt`) gradient arc, zero endpoint dot
private struct WatchDialRing: View {
    let percent: Int?
    var doneOverride = false

    private var gradient: LinearGradient {
        let state: AgentVisualState
        if doneOverride { state = .done }
        else if let p = percent, p <= 10 { state = .highRisk }
        else if let p = percent, p <= 25 { state = .pending }
        else { state = .done }
        let spec = state.palette
        return LinearGradient(colors: [spec.color, spec.highlight], startPoint: .topLeading, endPoint: .bottomTrailing)
    }

    var body: some View {
        let r: CGFloat = 12.0
        let circ = 2 * CGFloat.pi * r
        return ZStack {
            if percent == nil && !doneOverride {
                Circle().stroke(Color.white.opacity(0.14), lineWidth: 1.4)
            } else if percent == 0 && !doneOverride {
                let seg = circ / 12
                Circle().stroke(Color.white.opacity(0.05), lineWidth: 1.7)
                Circle().stroke(Color(rgb: 0x882630),
                                style: StrokeStyle(lineWidth: 1.7, lineCap: .butt, dash: [seg * 0.56, seg * 0.44]))
                    .rotationEffect(.degrees(-90))
            } else {
                let tick = circ / 24
                let frac = doneOverride ? 1.0 : CGFloat(max(0, min(100, percent ?? 0))) / 100
                Circle().stroke(Color.white.opacity(0.08), lineWidth: 1.6)
                Circle().stroke(Color.white.opacity(0.12),
                                style: StrokeStyle(lineWidth: 2.1, lineCap: .butt, dash: [tick * 0.22, tick * 0.78]))
                    .rotationEffect(.degrees(-90))
                Circle().trim(from: 0, to: frac)
                    .stroke(gradient, style: StrokeStyle(lineWidth: 1.9, lineCap: .butt))
                    .rotationEffect(.degrees(-90))
            }
        }
    }
}

/// Active-only HiDPI optical stardust (`Canvas` + `.plusLighter` blend).
/// Completely skipped in `idle` and `error` (zero CPU/GPU wakeups).
private struct StardustOverlay: View {
    let state: AgentVisualState
    let elapsed: Double

    var body: some View {
        Canvas { ctx, size in
            let pal = state.palette.sd
            guard !pal.isEmpty else { return }
            let cx = size.width * 0.5, cy = size.height * 0.5
            let ringR: CGFloat = 12.2
            let period: Double
            switch state {
            case .thinking: period = 3.8
            case .running: period = 2.4
            case .pending: period = 2.8
            case .highRisk: period = 1.9
            case .question: period = 2.4
            default: period = 3.4
            }
            ctx.blendMode = .plusLighter
            // Deterministic tangent embers emitted along active spinner tip (7/s, life 0.85..1.15s).
            let slotIndex = Int(floor(elapsed * 7.0))
            for k in max(0, slotIndex - 8)...slotIndex {
                let birth = Double(k) / 7.0
                let life = 0.78 + Double((k &* 37) % 10) * 0.04
                let age = elapsed - birth
                guard age >= 0 && age < life else { continue }
                let seed = Double((k &* 131) % 997) / 997.0
                let ea = state == .pending
                    ? (-Double.pi / 2 + (seed - 0.5) * 2.0)
                    : ((birth / period) * 2 * Double.pi - Double.pi / 2)
                let vx = -sin(ea) * 3.4 + cos(ea) * 1.7
                let vy = cos(ea) * 3.4 + sin(ea) * 1.7
                let px = cx + CGFloat(cos(ea)) * ringR + CGFloat(vx * age)
                let py = cy + CGFloat(sin(ea)) * ringR + CGFloat(vy * age)
                let er = CGFloat(0.45 + seed * 0.45)
                let alpha = sin((age / life) * Double.pi) * 0.85
                let col = Color(rgb: pal[abs(k) % pal.count]).opacity(alpha)
                ctx.fill(Path(ellipseIn: CGRect(x: px - er, y: py - er, width: er * 2, height: er * 2)), with: .color(col))
            }
            // Up to 2 crisp four-point optical glints (life 2.0s).
            for slot in 0..<2 {
                let offset = Double(slot) * 1.13
                let cycle = floor((elapsed + offset) / 2.2)
                let age = (elapsed + offset) - cycle * 2.2
                guard age >= 0 && age < 2.0 else { continue }
                let ga = fmod(cycle * 2.39996 + Double(slot) * 3.1, 2 * Double.pi)
                let gx = cx + CGFloat(cos(ga)) * ringR * 1.04
                let gy = cy + CGFloat(sin(ga)) * ringR * 1.04
                let a = sin((age / 2.0) * Double.pi)
                let p = CGFloat(2.6 * (0.65 + 0.35 * a))
                let s = p * 0.48
                let w: CGFloat = 0.35
                var star = Path()
                star.move(to: CGPoint(x: gx, y: gy - p))
                star.addQuadCurve(to: CGPoint(x: gx + s, y: gy), control: CGPoint(x: gx + w, y: gy - w))
                star.addQuadCurve(to: CGPoint(x: gx, y: gy + p), control: CGPoint(x: gx + w, y: gy + w))
                star.addQuadCurve(to: CGPoint(x: gx - s, y: gy), control: CGPoint(x: gx - w, y: gy + w))
                star.addQuadCurve(to: CGPoint(x: gx, y: gy - p), control: CGPoint(x: gx - w, y: gy - w))
                star.closeSubpath()
                ctx.fill(star, with: .color(Color.white.opacity(a * 0.92)))
            }
        }
        .frame(width: 40, height: 40)
        .allowsHitTesting(false)
    }
}

/// Unified 4-layer icon slot (`Layer 0` ambient + `Layer 1` dotless watch dial / active rings +
/// `Layer 2` 3× blur-free breathing icon + `Layer 3` active-only stardust).
/// Zero inner circle, zero square backing tile, zero endpoint dots, zero timer in `idle` / `error`.
private struct Ring: View {
    let item: AgentInfo
    let state: AgentVisualState
    let phaseStart: TimeInterval
    let doneStart: TimeInterval
    let allowMotion: Bool
    let breathRadius: CGFloat?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func breathScale(elapsed: Double) -> CGFloat {
        guard breathRadius != nil else { return 1 }
        switch state {
        case .thinking: return CGFloat(1.0 - 0.06 * cos(elapsed / 3.8 * 2 * Double.pi))
        case .running:  return CGFloat(1.0015 - 0.0285 * cos(elapsed / 2.4 * 2 * Double.pi))
        default:        return 1.0
        }
    }

    @ViewBuilder private func errorArcs() -> some View {
        ZStack {
            ForEach(0..<4, id: \.self) { q in
                Circle().trim(from: 0.04, to: 0.21)
                    .stroke(state.palette.color, style: StrokeStyle(lineWidth: 1.8, lineCap: .round))
                    .rotationEffect(.degrees(Double(q) * 90 - 90))
            }
        }
    }

    @ViewBuilder private func activeLayer(elapsed: Double, doneElapsed: Double) -> some View {
        let spec = state.palette
        ZStack {
            // Layer 1 sonar pulses (`pending` = 1 amber, `high-risk` = 2 crimson staggered 0.56s).
            if state == .pending {
                let u = (elapsed / 2.8).truncatingRemainder(dividingBy: 1.0)
                let ease = 1 - pow(1 - u, 2)
                Circle().stroke(spec.color, lineWidth: 1.1)
                    .scaleEffect(1.0 + 0.36 * ease).opacity(0.78 * (1 - ease))
            } else if state == .highRisk {
                ForEach([0.0, 0.56], id: \.self) { stagger in
                    let u = ((elapsed + stagger) / 2.3).truncatingRemainder(dividingBy: 1.0)
                    let ease = 1 - pow(1 - u, 2)
                    Circle().stroke(stagger == 0 ? spec.color : spec.highlight, lineWidth: 1.1)
                        .scaleEffect(1.0 + 0.36 * ease).opacity(0.78 * (1 - ease))
                }
            }

            switch state {
            case .thinking:
                Circle().stroke(AngularGradient(
                    stops: [
                        .init(color: .clear, location: 0.0),
                        .init(color: .clear, location: 0.43),
                        .init(color: spec.color, location: 0.65),
                        .init(color: spec.highlight, location: 0.85),
                        .init(color: Color.white.opacity(0.95), location: 0.96),
                        .init(color: .clear, location: 1.0),
                    ], center: .center), lineWidth: 2.0)
                    .rotationEffect(.degrees((elapsed / 3.8) * 360 - 90))
            case .running:
                Circle().stroke(AngularGradient(
                    stops: [
                        .init(color: .clear, location: 0.0),
                        .init(color: .clear, location: 0.17),
                        .init(color: spec.color.opacity(0.35), location: 0.26),
                        .init(color: spec.highlight, location: 0.43),
                        .init(color: .white, location: 0.49),
                        .init(color: .clear, location: 0.51),
                        .init(color: .clear, location: 0.83),
                        .init(color: spec.highlight.opacity(0.48), location: 0.92),
                        .init(color: .clear, location: 0.99),
                    ], center: .center), lineWidth: 2.0)
                    .rotationEffect(.degrees((elapsed / 2.4) * 360 - 90))
            case .pending:
                let u = (elapsed / 2.8).truncatingRemainder(dividingBy: 1.0)
                let beat: Double = u < 0.18 ? 0.55 + 0.45 * (u / 0.18)
                    : u < 0.32 ? 1.0 - 0.35 * ((u - 0.18) / 0.14)
                    : u < 0.48 ? 0.65 + 0.31 * ((u - 0.32) / 0.16)
                    : u < 0.72 ? 0.96 - 0.41 * ((u - 0.48) / 0.24) : 0.55
                Circle().stroke(LinearGradient(colors: [spec.color, spec.highlight, Color(rgb: spec.coreHex)],
                                               startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 2.0)
                    .opacity(beat)
            case .highRisk:
                Circle().stroke(AngularGradient(
                    stops: [
                        .init(color: .clear, location: 0.0),
                        .init(color: .clear, location: 0.125),
                        .init(color: spec.color.opacity(0.58), location: 0.25),
                        .init(color: spec.color, location: 0.42),
                        .init(color: Color(rgb: spec.coreHex), location: 0.486),
                        .init(color: .clear, location: 0.505),
                        .init(color: .clear, location: 0.64),
                        .init(color: spec.color, location: 0.805),
                        .init(color: spec.highlight, location: 0.95),
                        .init(color: .clear, location: 1.0),
                    ], center: .center), lineWidth: 2.0)
                    .rotationEffect(.degrees((elapsed / 1.9) * 360 - 90))
            case .question, .unread:
                Circle().stroke(LinearGradient(colors: [spec.color, spec.highlight],
                                               startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 2.0)
                    .opacity(0.92)
            case .done:
                WatchDialRing(percent: 100, doneOverride: true)
                if doneElapsed < 0.85 {
                    let p = min(1.0, max(0.0, doneElapsed / 0.85))
                    let eased = 1.0 - pow(1.0 - p, 3)
                    Circle().stroke(AngularGradient(
                        stops: [
                            .init(color: .clear, location: 0.0),
                            .init(color: .clear, location: 0.79),
                            .init(color: Color.white.opacity(0.95), location: 0.96),
                            .init(color: .clear, location: 1.0),
                        ], center: .center), lineWidth: 2.0)
                        .rotationEffect(.degrees(eased * 360 - 90))
                }
            case .idle, .error:
                EmptyView()
            }

            AgentLogo(agent: item.agent, side: 16, breathScale: breathScale(elapsed: elapsed), iconOpacity: 1.0)
            StardustOverlay(state: state, elapsed: elapsed)
        }
        .background {
            if let breathRadius {
                let period = state == .running ? 2.4 : 2.8
                let pulse = 0.19 - 0.09 * cos(elapsed / period * 2 * Double.pi)
                let radius = 10 + breathRadius
                Circle().fill(RadialGradient(colors: [spec.color.opacity(pulse), .clear],
                                            center: .center, startRadius: 0, endRadius: radius))
                    .frame(width: radius * 2, height: radius * 2)
            }
        }
    }

    var body: some View {
        let reading = item.leading
        let depleted = state == .idle && reading?.percent == 0
        return Group {
            if state.isActive && allowMotion && !reduceMotion {
                TimelineView(.animation(minimumInterval: 1.0 / 60)) { _ in
                    let now = ProcessInfo.processInfo.systemUptime
                    activeLayer(elapsed: max(0, now - phaseStart), doneElapsed: max(0, now - doneStart))
                }
            } else {
                // Idle / Error / Reduced Motion: 100% static, zero timers, zero CPU/GPU wakeups!
                ZStack {
                    if state == .error {
                        errorArcs()
                    } else if state == .done {
                        WatchDialRing(percent: 100, doneOverride: true)
                    } else if state.isActive {
                        Circle().stroke(state.palette.color, lineWidth: 2)
                    } else {
                        WatchDialRing(percent: reading?.percent)
                    }
                    AgentLogo(agent: item.agent, side: 16, breathScale: 1.0, iconOpacity: depleted ? 0.45 : 1.0)
                }
            }
        }
        .frame(width: 26, height: 26)
        .accessibilityHidden(true)
    }
}

@MainActor
private func slotBreathRadius(_ hub: HubState, _ state: AgentVisualState) -> CGFloat? {
    let mode = hub.option("breath_when")
    switch state {
    case .pending, .question, .unread, .highRisk: guard mode == 1 || mode == 3 else { return nil }
    case .running, .thinking: guard mode == 2 || mode == 3 else { return nil }
    default: return nil
    }
    return CGFloat(hub.adjustment(.radius))
}

@MainActor
private struct SlotReading: View {
    let item: AgentInfo
    var body: some View {
        if let value = item.stripValue {
            Text(value).font(.system(size: 9, weight: .semibold, design: .monospaced))
                .foregroundColor(readingTint(item.leading)).lineLimit(1).minimumScaleFactor(0.78)
                .frame(maxWidth: 43).padding(.horizontal, 3).padding(.vertical, 1)
                .background(Color.shell, in: Capsule()).offset(x: 4, y: 3)
        }
    }
}

@MainActor
struct Quota: View {
    @ObservedObject var hub: HubState
    let item: AgentInfo
    let width: CGFloat
    @State private var hover = false
    private func openQuota() {
        hub.openMeter(item.agent)
    }
    var body: some View {
        let slotState = hub.stateFor(item.agent)
        Button(action: openQuota) {
            HStack(spacing: width < 73 ? 3 : 6) {
                Ring(item: item, state: slotState,
                     phaseStart: hub.phaseStartFor(item.agent),
                     doneStart: hub.doneStartFor(item.agent),
                     allowMotion: hub.allowsRim,
                     breathRadius: slotBreathRadius(hub, slotState))
                    .scaleEffect(width == 44 ? 1.5 : 1)
                    .frame(width: width == 44 ? 44 : 26, height: width == 44 ? 44 : 26)
                    // Layer 4 unclipped bottom-right badge with 2pt #050507 cutout border.
                    .overlay(alignment: .bottomTrailing) {
                        let info = hub.countFor(item.agent)
                        if info.0 > 0 {
                            let badgeState: AgentVisualState = slotState != .idle ? slotState : (info.1 ? .pending : .unread)
                            MeterBadge(count: info.0, waiting: info.1, numbers: hub.snapshot.options.showCounts,
                                       pulse: hub.cueFor(item.agent), state: badgeState)
                                .offset(x: 3, y: 3)
                        } else if width == 44 && hub.snapshot.options.showUsage {
                            SlotReading(item: item)
                        }
                    }
                if width >= 52, hub.snapshot.options.showUsage, let value = item.stripValue {
                    Text(value).monospacedDigit().font(.system(size: width < 73 ? 11 : 13, weight: .medium))
                        .foregroundColor(readingTint(item.leading))
                        .lineLimit(1).minimumScaleFactor(0.8)
                }
            }
            .frame(width: width, height: width == 44 ? 44 : 32)
            .background(hover ? Color.white.opacity(0.08) : .clear, in: Capsule())
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .overlay(DragSurface(click: openQuota, moved: { hub.moveHUD(false) }))
        .onHover { inside in
            hover = inside
            hub.previewQuota(item.agent, inside: inside)
        }
        .accessibilityLabel(Text(item.summary))
        .accessibilityHint("单个会话直接打开，多个会话显示列表")
    }
}

@MainActor
private struct Peek: View {
    let item: AgentInfo
    let theme: HubTheme
    let row: Session?
    let state: AgentVisualState
    private func amount(_ name: String, _ value: QuotaReading?, _ reset: Double?) -> some View {
        HStack(spacing: 8) {
            Text(name).foregroundColor(.dim).frame(width: 55, alignment: .leading)
            if let p = value?.percent {
                GeometryReader { geo in
                    Capsule().fill(Color.hairline).overlay(alignment: .leading) {
                        Capsule().fill(readingTint(value)).frame(width: geo.size.width * CGFloat(p) / 100)
                    }
                }.frame(height: 4)
            } else { Spacer(minLength: 0) }
            Text(value?.compact ?? "—").foregroundColor(readingTint(value))
            Text(AgentInfo.time(value == nil ? nil : reset).map { "\($0) 重置" } ?? "—")
                .foregroundColor(.dim).frame(width: 94, alignment: .trailing)
        }
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 7) {
                AgentLogo(agent: item.agent, side: 16)
                Text(item.agent).fontWeight(.semibold)
                Spacer()
                if let row { SessionStatus(item: row, state: state) }
                else { Text(item.price ?? "点按查看会话").foregroundColor(.muted) }
            }
            if let row {
                Text(row.panelTitle + (row.project.isEmpty ? "" : "  ·  " + row.project))
                    .font(.system(size: 11)).foregroundColor(.dim).truncationMode(.middle)
            }
            if item.leading == nil {
                Text(item.detail ?? item.hint ?? "暂无可用的额度数据").foregroundColor(.dim).lineLimit(2)
            } else {
                amount(item.shortCaption, item.primary, item.resetAt)
                amount(item.longCaption, item.secondary, item.weeklyResetAt)
            }
        }
        .font(.system(size: 12, weight: .medium)).monospacedDigit().lineLimit(1)
        .minimumScaleFactor(0.8).padding(.horizontal, 14).frame(width: 300, height: 122)
        .background(theme.cardSurface, in: RoundedRectangle(cornerRadius: 17, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 17, style: .continuous).strokeBorder(Color.hairline))
        .allowsHitTesting(false)
    }
}

@MainActor
struct SessionSlot: View {
    @ObservedObject var hub: HubState
    let row: Session
    var compact = false

    var body: some View {
        let side: CGFloat = compact ? 34 : 44
        let state = hub.visualState(for: row)
        let account = hub.account(for: row)
        return Button { hub.openSlot(row) } label: {
            Ring(item: account, state: state,
                 phaseStart: hub.phaseStartFor(row.agent), doneStart: hub.doneStartFor(row.agent),
                 allowMotion: hub.allowsRim && state != .done, breathRadius: slotBreathRadius(hub, state))
                .scaleEffect(compact ? 1 : 1.5)
                .frame(width: side, height: side)
                .overlay(alignment: .bottomTrailing) {
                    if hub.needsAttention(row) {
                        MeterBadge(count: 1, waiting: row.pending, numbers: hub.snapshot.options.showCounts,
                                   pulse: hub.cueFor(row.agent), state: state)
                    } else if !compact && hub.snapshot.options.showUsage {
                        SlotReading(item: account)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .overlay(DragSurface(click: { hub.openSlot(row) }, moved: { hub.moveHUD(false) }))
        .onHover { hub.previewSlot(row, inside: $0) }
        .accessibilityLabel(Text("\(row.agent)，\(row.panelTitle)，\(state.palette.label)"))
        .accessibilityHint("打开此会话")
    }
}

@MainActor
struct Bar: View {
    @ObservedObject var hub: HubState
    let vertical: Bool
    @ViewBuilder private func contents(_ metrics: StripMetrics) -> some View {
        if !metrics.sessions.isEmpty {
            ForEach(metrics.sessions, id: \.key) { item in
                SessionSlot(hub: hub, row: item)
            }
        } else if !metrics.agents.isEmpty {
            ForEach(metrics.agents) { item in
                Quota(hub: hub, item: item, width: 44)
            }
        } else {
            Image(nsImage: hub.icon).resizable().scaledToFit().frame(width: 32, height: 32)
            if !vertical { Text("AgentHub").font(.system(size: 14, weight: .semibold)) }
        }
        Button { hub.openAllSessions() } label: {
            Image(systemName: vertical ? (hub.placement == .right ? "chevron.left" : "chevron.right")
                                      : (hub.placement == .bottom ? "chevron.up" : "chevron.down"))
                .font(.system(size: 11, weight: .semibold)).foregroundColor(.dim)
                .frame(width: 26, height: 26)
                .background(Color.iconWell, in: Circle())
                .overlay(Circle().strokeBorder(Color.hairline))
                .contentShape(Circle())
        }
        .buttonStyle(.plain).help("展开会话列表").accessibilityLabel("展开会话列表")
    }

    var body: some View {
        let metrics = hub.strip
        let form = ShellForm.from(placement: hub.placement, hasNotch: hub.option("notch") == 1)
        let shell = FluidShellShape(form: form, earR: form.hasEars ? 16 : 0,
                                    cornerR: vertical ? 19 : 22, meniscusBow: 0)
        let size = vertical ? StripMetrics.verticalSize : StripMetrics.horizontalSize
        return Group {
            if let band = hub.topBand, hub.placement == .top {
                let contour = TopBand.contour(height: band.height)
                NotchStrip(hub: hub, band: band)
                    .background(Color.black.clipShape(TopSilhouette()))
                    .overlay(IslandRim(hub: hub, shell: contour).padding(.horizontal, contour.earR))
            } else {
                Group {
                    if vertical {
                        VStack(spacing: 9) { contents(metrics) }
                    } else {
                        HStack(spacing: 11) { contents(metrics) }
                    }
                }
                .frame(width: size.width, height: size.height)
                .background {
                    HubBarSurface(theme: hub.theme).clipShape(shell)
                    DragSurface(click: { hub.openAllSessions() }, moved: { hub.moveHUD(false) })
                }
                .overlay(IslandRim(hub: hub, shell: shell))
            }
        }
    }
}

@MainActor
private struct SessionHeader: View {
    let item: Session
    var showAgent = false
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 7) {
                Image(systemName: "folder").accessibilityHidden(true).foregroundColor(.dim)
                Text(item.project.isEmpty || item.project == item.agent ? "#" + item.threadTag : item.project)
                    .foregroundColor(.dim).lineLimit(1).truncationMode(.middle)
                    .help(item.cwd.isEmpty ? item.project : item.cwd)
                Spacer(minLength: 2)
                if showAgent { Text(item.agent).fixedSize() }
                Text(item.lastUpdate).monospacedDigit().lineLimit(1).fixedSize()
            }.font(.system(size: 11, weight: .medium)).foregroundColor(.dim)
            HStack(spacing: 6) {
                let title = item.panelTitle
                Text(title).font(.system(size: 14, weight: .semibold))
                    .lineLimit(1).truncationMode(.tail).help(title)
                Spacer(minLength: 2)
                SessionStatus(item: item, state: AgentVisualState.from(session: item))
            }
        }
    }
}

/// Same five strokes as the Windows pulse glyph. An inactive panel can
/// recolor template symbols, so draw the strokes in the actual status ink.
private struct ActiveWave: View {
    private let heights: [CGFloat] = [4.33, 9.67, 13.67, 7.0, 4.33]
    var body: some View {
        HStack(spacing: 1.33) {
            ForEach(0..<5, id: \.self) { i in
                Capsule().fill(Color.actionBlue)
                    .frame(width: 1.67, height: heights[i])
            }
        }
        .frame(width: 20, height: 16)
        .accessibilityElement(children: .ignore).accessibilityLabel("任务正在执行")
    }
}

struct SessionStatus: View {
    let item: Session
    let state: AgentVisualState
    var body: some View {
        let accent = state == .idle ? Color.dim : state.palette.color
        let title = state == .unread ? "未读回复" : item.statusTitle
        HStack(spacing: 5) {
            if state == .running && title == state.palette.label {
                ActiveWave()
            } else {
                Circle().fill(accent).frame(width: 6, height: 6)
                Text(title).font(.system(size: 11, weight: .semibold))
            }
        }
        .foregroundColor(accent).padding(.horizontal, 7).frame(height: 20)
        .background(accent.opacity(0.13), in: Capsule())
        .overlay(Capsule().strokeBorder(accent.opacity(0.31), lineWidth: 0.7))
        .fixedSize()
    }
}

@MainActor
private struct SessionCard: View {
    @ObservedObject var hub: HubState
    let state: AgentVisualState
    let item: Session
    let hasDraft: Bool
    let canReturn: Bool
    let action: () -> Void
    @State private var hover = false

    private var deliveryNotice: Bool {
        item.sendingDesktop || item.delivery == "rejected" || item.delivery == "unknown"
    }

    private func preview(_ title: String) -> String {
        if deliveryNotice { return item.guidance }
        let update = panelLabel(item.updatePreview)
        if !update.isEmpty && update != title { return update }
        let prompt = panelLabel(item.promptPreview)
        return prompt != title ? prompt : ""
    }

    private var step: Bool {
        item.status == "running" && item.total > 0 && (0...item.total).contains(item.step)
    }

    private var heading: some View {
        let title = item.panelTitle
        let tag = item.project.isEmpty || item.project == item.agent ? item.agent : item.project
        return HStack(spacing: 7) {
            Text(title).font(.system(size: 13, weight: .semibold))
                .lineLimit(1).truncationMode(.tail).help(title)
            if hub.panelWidth >= 590 {
                Text(tag).font(.system(size: 10.5, design: .monospaced))
                    .foregroundColor(.dim).lineLimit(1).truncationMode(.middle)
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(Color.thumb, in: RoundedRectangle(cornerRadius: 5))
                    .frame(maxWidth: 136, alignment: .leading).layoutPriority(-1)
            }
            if step {
                Text("步骤 \(item.step)/\(item.total)").font(.system(size: 10, design: .monospaced))
                    .foregroundColor(state.palette.color).fixedSize()
            }
            if hasDraft && !item.channelBusy {
                Text("草稿").font(.system(size: 11)).foregroundColor(.honey).fixedSize()
            }
        }
    }

    private var slot: some View {
        Ring(item: hub.account(for: item), state: state, phaseStart: hub.phaseStartFor(item.agent),
             doneStart: hub.doneStartFor(item.agent), allowMotion: hub.allowsRim && state != .done,
             breathRadius: nil)
            .scaleEffect(1.2)
            .frame(width: 36, height: 36)
            .overlay(alignment: .bottomTrailing) {
                if item.pending || state == .unread {
                    MeterBadge(count: 1, waiting: item.pending, numbers: hub.snapshot.options.showCounts,
                               pulse: nil, state: state).offset(x: 2, y: 2)
                }
            }
    }

    var body: some View {
        let snippet = preview(item.panelTitle)
        let emphasized = state == .unread
        let surface = emphasized ? state.palette.color.opacity(hover ? 0.09 : 0.045)
                                 : (hover ? Color.thumb : Color.card)
        return Button(action: action) {
            HStack(spacing: 12) {
                if emphasized { Circle().fill(state.palette.color).frame(width: 7, height: 7) }
                slot
                VStack(alignment: .leading, spacing: 3) {
                    heading
                    Text(snippet.isEmpty ? item.lastUpdate : snippet)
                        .font(.system(size: 11.5)).lineLimit(1).help(snippet)
                        .foregroundColor(deliveryNotice ? item.tint : (emphasized ? .primary : .dim))
                    if step {
                        GeometryReader { area in
                            Capsule().fill(Color.hairline).overlay(alignment: .leading) {
                                Capsule().fill(state.palette.color)
                                    .frame(width: area.size.width * CGFloat(item.step) / CGFloat(item.total))
                            }
                        }.frame(maxWidth: 160, maxHeight: 3)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                SessionStatus(item: item, state: state)
                if canReturn { Color.clear.frame(width: 93, height: 26) }
                Image(systemName: "chevron.right").font(.system(size: 11)).foregroundColor(.muted)
            }
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity).frame(height: SessionWheel.row)
            .background(surface)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).onHover { hover = $0 }
        .help([item.agent, item.cwd, item.lastUpdate].filter { !$0.isEmpty }.joined(separator: " · "))
    }
}

@MainActor
private struct SessionList: View {
    @ObservedObject var hub: HubState
    @StateObject private var order = SessionOrder()
    private func session(_ row: Session, last: Bool) -> some View {
        let canReturn = row.canOpenOriginal && !hub.snapshot.demo
        return SessionCard(hub: hub, state: hub.visualState(for: row), item: row, hasDraft: hub.drafts[row.key]?.isEmpty == false,
                           canReturn: canReturn && hub.panelWidth >= 535) {
            hub.openSession(row)
        }
        .frame(height: SessionWheel.row)
        .overlay(alignment: .trailing) {
            if canReturn && hub.panelWidth >= 535 {
                Button { hub.openOriginal(row) } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.up.right")
                        Text("回到原会话")
                    }
                    .font(.system(size: 11, weight: .medium))
                    .frame(width: 93, height: 25)
                    .background(Color.iconWell, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Color.hairlineStrong))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain).padding(.trailing, 35)
                .accessibilityLabel(Text("回到原会话，" + row.panelTitle))
            }
        }
        .contextMenu {
            Button("查看此会话") { hub.openSession(row) }
            if canReturn { Button("回到原会话") { hub.openOriginal(row) } }
            if hub.unread.contains(row.key) {
                Button("标为已读") { hub.markViewed(row.key) }
            }
        }
        .overlay(alignment: .bottom) {
            if !last { Color.hairline.frame(height: 1).padding(.leading, 62).padding(.trailing, 14) }
        }
    }

    private func heading(_ group: HubState.SessionSection) -> some View {
        let agent: AgentInfo? = hub.groupByStatus ? nil : group.rows.first.map { hub.account(for: $0) }
        return HStack(spacing: 7) {
            if let agent { AgentLogo(agent: agent.agent, side: 15) }
            Text(group.id).fontWeight(.semibold).foregroundColor(.primary)
            Text("\(group.rows.count) 个会话").font(.system(size: 11)).foregroundColor(.muted)
            Spacer()
            if let agent, let reading = agent.primary ?? agent.secondary {
                Button {
                    hub.usageAnchor = agent.agent
                    hub.open(.usage)
                } label: {
                    HStack(spacing: 8) {
                        Text((agent.primary != nil ? agent.shortCaption : agent.longCaption)
                             + " 剩余 " + reading.compact)
                            .font(.system(size: 10.5, design: .monospaced))
                            .foregroundColor(readingTint(reading))
                        if let percent = reading.percent {
                            Capsule().fill(Color.hairline).frame(width: 52, height: 4)
                                .overlay(alignment: .leading) {
                                    Capsule().fill(readingTint(reading))
                                        .frame(width: 52 * CGFloat(percent) / 100, height: 4)
                                }
                        }
                    }
                }.buttonStyle(.plain).help("查看用量与重置时间")
            }
        }
        .font(.system(size: 12)).foregroundColor(.dim).lineLimit(1)
        .padding(.horizontal, 4).frame(height: SessionWheel.heading)
    }

    var body: some View {
        let groups = hub.sections(for: order.arrange(hub.listRows))
        let rows = groups.flatMap(\.rows)
        let ids = rows.map(\.id)
        let offsets = SessionWheel.offsets(groups.map { $0.rows.count })
        return Group {
            if rows.isEmpty && !hub.sessionQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                VStack(spacing: 12) {
                    Image(systemName: "magnifyingglass").font(.system(size: 23)).foregroundColor(.dim)
                    Text("当前筛选下没有匹配的会话").font(.system(size: 14, weight: .medium))
                    Button("清空搜索") { hub.sessionQuery = "" }.buttonStyle(Chip(fg: .sky))
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if rows.isEmpty {
                VStack(spacing: 15) {
                    Image(nsImage: hub.icon).resizable().interpolation(.none)
                        .scaledToFit().frame(width: 68, height: 68)
                    Text(hub.filter == 1 ? "没有待处理事项" : hub.filter == 2 ? "暂无活跃任务" : "开始你的第一个会话")
                        .font(.system(size: 17, weight: .semibold))
                    if hub.filter == 0 {
                        Text(hub.snapshot.watching ? "可以在接入状态中检查智能体。" :
                             "开启本机观察后可查看已有会话。")
                            .foregroundColor(.dim).multilineTextAlignment(.center)
                        HStack(spacing: 10) {
                            if !hub.snapshot.demo && !hub.snapshot.watching {
                                Button("开启本机观察") { _ = hub.perform("watch", ["enabled": true]) }
                                    .modifier(HubPrimary())
                            } else {
                                Button("接入状态") { hub.open(.usage) }.buttonStyle(Chip())
                            }
                            if !hub.snapshot.demo {
                                Button("新建任务") { hub.open(.start) }
                                    .modifier(HubPrimary())
                            }
                            if !hub.snapshot.demo {
                                Button("体验演示") { hub.demonstration(true) }.buttonStyle(Chip())
                            }
                        }
                    } else {
                        Button("查看全部会话") { hub.filter = 0 }.buttonStyle(Chip())
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(groups) { group in
                            heading(group)
                            let shape = RoundedRectangle(cornerRadius: 11, style: .continuous)
                            LazyVStack(spacing: 0) {
                                ForEach(group.rows) { row in
                                    session(row, last: row.id == group.rows.last?.id)
                                }
                            }
                            .clipShape(shape)
                            .overlay(shape.strokeBorder(Color.hairline, lineWidth: 0.8).allowsHitTesting(false))
                        }
                    }
                    .padding(.horizontal, 3)
                    .background(ListScrollBridge(hub: hub, order: order, ids: ids, offsets: offsets))
                }
                .scrollContentBackground(.hidden)
                .onHover { order.hover($0, ids: ids) }
                .onDisappear { order.reset() }
                .transaction { $0.animation = nil }
            }
        }
    }
}

// On macOS TextEditor can reserve a full-height track even for a single
// line. Leave the system's scrolling and input method intact, and hide only
// the unused scroller of the editable text view beneath this background.
@MainActor
private struct EditorScroller: NSViewRepresentable {
    var compact = false
    final class Probe: NSView {
        var compact = false
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        private var pending = false
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            schedule()
        }

        override func layout() {
            super.layout()
            schedule()
        }

        // SwiftUI installs the editor and restores system scroller preferences
        // during the update. Apply the fallback after that layout pass.
        func schedule() {
            guard window != nil, !pending else { return }
            pending = true
            DispatchQueue.main.async { [weak self] in
                self?.pending = false
                self?.configure()
            }
        }

        private func configure() {
            guard let host = window?.contentView, !bounds.isEmpty else { return }
            let center = NSPoint(x: bounds.midX, y: bounds.midY)
            func editor(in view: NSView) -> NSScrollView? {
                // A SwiftUI wrapper may have empty bounds. Only test the
                // actual editor's viewport and leave the transcript alone.
                if let scroll = view as? NSScrollView,
                   let text = scroll.documentView as? NSTextView, text.isEditable,
                   scroll.bounds.contains(scroll.convert(center, from: self)) { return scroll }
                for child in view.subviews {
                    if let scroll = editor(in: child) { return scroll }
                }
                return nil
            }
            guard let scroll = editor(in: host) else { return }
            // Legacy "Always show scroll bars" reserves a gray track even
            // on a one-line reply. Only remove its knob and track. The
            // clip view still scrolls for gestures and caret movement.
            if scroll.scrollerStyle != .overlay { scroll.scrollerStyle = .overlay }
            if !scroll.autohidesScrollers { scroll.autohidesScrollers = true }
            if compact && scroll.hasVerticalScroller { scroll.hasVerticalScroller = false }
        }
    }
    func makeNSView(context: Context) -> Probe {
        let probe = Probe(frame: .zero)
        probe.compact = compact
        return probe
    }
    func updateNSView(_ probe: Probe, context: Context) { probe.schedule() }
}

@MainActor
private struct ChatAvatarPicker: View {
    @AppStorage("chatAvatars") private var avatars = true
    @AppStorage("chatPetAvatar") private var petAvatar = false
    private var avatar: ChatAvatar { avatars ? (petAvatar ? .pet : .agent) : .hidden }

    var body: some View {
        Picker("聊天头像", selection: Binding(get: { avatar }, set: { selection in
            if selection != .hidden { petAvatar = selection == .pet }
            avatars = selection != .hidden
        })) {
            ForEach(ChatAvatar.allCases, id: \.self) { mode in
                Text(mode.rawValue).tag(mode)
            }
        }
        .pickerStyle(.inline)
    }
}

@MainActor
private struct ReplyEditor: View {
    @ObservedObject var hub: HubState
    @Binding var text: String
    let row: Session
    let label: String
    let valid: Bool
    var placeholder = "输入消息…"
    var busy = false
    let action: () -> Void
    @FocusState private var focused: Bool
    @AppStorage("chatAvatars") private var avatars = true
    @AppStorage("chatPetAvatar") private var petAvatar = false

    private var route: String {
        if label == "已复制" { return label }
        if label == "复制草稿" { return "只读 · 复制到原窗口发送" }
        if busy || row.verifying { return "正在核对原会话…" }
        if row.relay == "queue" || row.zSupplement { return "本轮结束后发送" }
        if row.checkingReply { return "发送时核对原会话" }
        if row.relay == "delivered" || row.delivery == "accepted" { return "已送达" }
        return "当前会话"
    }

    private var avatarMenu: some View {
        let mode: ChatAvatar = avatars ? (petAvatar ? .pet : .agent) : .hidden
        return Menu {
            ChatAvatarPicker()
        } label: {
            HStack(spacing: 5) {
                Image(systemName: avatars ? (petAvatar ? "pawprint" : "person.crop.circle") : "person.crop.circle.badge.minus")
                    .font(.system(size: 15))
                Text(mode.rawValue)
                Image(systemName: "chevron.down").font(.system(size: 9, weight: .semibold))
            }
            .frame(minHeight: 28).contentShape(Rectangle())
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .accessibilityLabel("聊天头像").accessibilityValue(Text(mode.rawValue))
        .help("切换聊天头像")
    }

    private var editorSymbol: String {
        if label == "连接原会话" { return "link" }
        if label == "复制草稿" { return "doc.on.doc" }
        if label == "已复制" { return "checkmark" }
        return "arrow.up"
    }

    private func focusEditor() {
        hub.activateEditor()
        focused = true
    }

    private func perform() {
        guard valid, !busy else { return }
        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
        action()
    }

    var body: some View {
        let edge = RoundedRectangle(cornerRadius: 16, style: .continuous)
        let enabled = valid && !busy
        let shortcut = label == "复制草稿" || label == "已复制" ? "  ⌘↩" : "  ↩  ·  ⇧↩ 换行"
        return VStack(spacing: 6) {
            // Keep the same TextEditor (and its input method) while the draft grows.
            Text(text.isEmpty ? " " : text + " ")
                .font(.system(size: 14))
                .lineLimit(4).padding(.horizontal, 5).padding(.vertical, 2)
                .frame(maxWidth: .infinity, minHeight: 22, alignment: .leading)
                .hidden()
                .accessibilityHidden(true)
                .overlay(alignment: .topLeading) {
                    TextEditor(text: $text).focused($focused)
                        .onChange(of: focused) { active in
                            hub.replyFocus = active ? hub.focusedConversation?.panelIdentity : nil
                        }
                        .onDisappear { if focused { hub.replyFocus = nil } }
                        .font(.system(size: 14)).scrollContentBackground(.hidden)
                        .scrollIndicators(.never)
                        .background(EditorScroller(compact: true))
                        .overlay(alignment: .topLeading) {
                            if text.isEmpty {
                                Text(placeholder).font(.system(size: 14)).foregroundColor(.dim)
                                    .lineLimit(1).padding(.horizontal, 5).padding(.top, 1)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .allowsHitTesting(false).accessibilityHidden(true)
                            }
                        }
                        .accessibilityLabel(Text(placeholder))
                        .simultaneousGesture(TapGesture().onEnded { focusEditor() })
                }
                .padding(.horizontal, 1)
            HStack(spacing: 9) {
                avatarMenu
                Circle().frame(width: 3, height: 3).opacity(0.65).accessibilityHidden(true)
                Text(route).lineLimit(1).help(row.guidance)
                Spacer(minLength: 0)
                Button { perform() } label: {
                    Group {
                        if busy {
                            ProgressView().controlSize(.small)
                        } else {
                            Image(systemName: editorSymbol)
                                .font(.system(size: editorSymbol == "arrow.up" ? 16 : 14, weight: .bold))
                        }
                    }
                    .frame(width: 30, height: 30)
                    .foregroundColor(enabled ? Color(rgb: 0x18181A) : Color(rgb: 0xB0B0B5))
                    .background(enabled ? Color.white : Color(rgb: 0x414145), in: Circle())
                    .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.return, modifiers: .command)
                .accessibilityLabel(Text(label)).help(label + shortcut)
                .disabled(!enabled)
            }
            .font(.system(size: 12)).foregroundColor(Color(rgb: 0xB0B0B5))
            .padding(.leading, 5)
        }
        .padding(.horizontal, 9).padding(.top, 12).padding(.bottom, 8)
        .background {
            edge.fill(Color(rgb: 0x252527)).contentShape(edge).onTapGesture { focusEditor() }
        }
        .overlay(edge.strokeBorder(Color.white.opacity(focused ? 0.28 : 0.10), lineWidth: 1)
            .allowsHitTesting(false))
    }
}

/// Keep a single native transcript mounted during theme changes, including
/// when the surrounding detail layout switches between one and two columns.
@MainActor
private struct ConversationPane: View {
    @ObservedObject var hub: HubState
    let row: Session
    let avatar: ChatAvatar
    let jump: Int
    let source: Bool
    private var rows: [HistoryMessage] { row.history ?? [] }
    var body: some View {
        VStack(spacing: 0) {
            if !rows.isEmpty {
                GeometryReader { size in
                    ConversationText(agent: row.agent, avatar: avatar, petRevision: hub.snapshot.pet?.revision ?? 0,
                                     viewportSize: size.size, rows: rows, jump: jump, duration: row.turnDuration, source: source,
                                     theme: hub.theme, motionAllowed: MotionPolicy.current(hub.snapshot.pet) == .normal)
                        .frame(width: size.size.width, height: size.size.height)
                }
            } else {
                VStack(spacing: 9) {
                    if row.historyLoading != true {
                        Image(systemName: "bubble.left.and.bubble.right")
                            .font(.system(size: 24)).foregroundColor(.dim)
                        Text("暂无可读的聊天记录").fontWeight(.medium)
                    }
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if let hint = row.historyHint, !hint.isEmpty, hint != row.guidance {
                Text(hint).font(.system(size: 12)).foregroundColor(.dim)
                    .lineLimit(rows.isEmpty ? 3 : 1).help(hint).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 8).padding(.bottom, 6)
            }
        }
    }
}

struct AgyDraft {
    let directory: String
    let text: String
    let withContext: Bool
}

/// Context is presented verbatim for review. The text remains editable, and
/// switching back never overwrites the user's reply draft on the original row.
@MainActor
struct AgyReview: View {
    @ObservedObject var hub: HubState
    let row: Session
    let draft: AgyDraft
    let back: () -> Void
    @State private var message: String
    @State private var reviewing = false

    init(hub: HubState, row: Session, draft: AgyDraft, back: @escaping () -> Void) {
        self.hub = hub
        self.row = row
        self.draft = draft
        self.back = back
        _message = State(initialValue: draft.text)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Button { back() } label: {
                    Label("返回对话", systemImage: "arrow.left")
                }.buttonStyle(Chip()).fixedSize()
                AgentLogo(agent: row.agent, side: 20)
                Text("新建 Antigravity 独立会话审阅")
                    .font(.system(size: 14.5, weight: .semibold)).lineLimit(1)
                Spacer()
                Picker("消息预览", selection: $reviewing) {
                    Text("编辑内容").tag(false)
                    Text("审阅全文").tag(true)
                }.labelsHidden().pickerStyle(.segmented).frame(width: 139)
            }
            .frame(height: 42)
            Text(draft.directory).lineLimit(1).truncationMode(.middle)
                .help(draft.directory).textSelection(.enabled).foregroundColor(.dim)
            Label(draft.withContext ?
                  "这是独立会话。请审阅对话摘录，移除不想发送的敏感内容。" :
                  "这是独立会话，不会继承原会话的聊天记录。",
                  systemImage: "exclamationmark.shield.fill")
                .font(.system(size: 12, weight: .medium)).foregroundColor(.honey)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading).padding(12)
                .background(Color.honey.opacity(0.09), in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Color.honey.opacity(0.3)))
            if reviewing {
                ScrollView {
                    Text(message).fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled).lineSpacing(3)
                        .frame(maxWidth: .infinity, alignment: .leading).padding(10)
                }.background(Color.card, in: RoundedRectangle(cornerRadius: 12))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                TextEditor(text: $message).font(.system(size: 14)).scrollContentBackground(.hidden)
                    .background(EditorScroller())
                    .onChange(of: message) { text in
                        guard hub.reviewKey == row.key else { return }
                        hub.review = (row.key, AgyDraft(directory: draft.directory, text: text, withContext: draft.withContext))
                    }
                    .padding(9).background(Color.card, in: RoundedRectangle(cornerRadius: 12))
                    .accessibilityLabel("独立会话的消息，发送前可修改")
                    .simultaneousGesture(TapGesture().onEnded { hub.activateEditor() })
            }
            HStack(spacing: 12) {
                Text(message.utf8.count > 32768 ? "文本过长，请缩短后再试。" : "通过本机 agy 发送，可能消耗额度。")
                    .font(.system(size: 12)).foregroundColor(message.utf8.count > 32768 ? .honey : .dim)
                Spacer(minLength: 0)
                Text("\(message.utf8.count) / 32768 字节").monospacedDigit()
                    .font(.system(size: 12)).foregroundColor(message.utf8.count > 32768 ? .honey : .dim)
                    .fixedSize()
                Button(reviewing ? "确认新建并发送  ↵" : "审阅全文  →") {
                    if let text = NSApp.keyWindow?.firstResponder as? NSTextView, text.hasMarkedText() { return }
                    if reviewing { hub.launchAgy(row, directory: draft.directory, text: message) }
                    else { reviewing = true }
                }
                .buttonStyle(Chip(fg: .white, bg: .actionBlue))
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ||
                          message.utf8.count > 32768 || !hub.canCreateAgy(row))
            }
        }.padding(.vertical, 10)
    }
}

@MainActor
private struct AgyComposer: View {
    @ObservedObject var hub: HubState
    let row: Session
    @Binding var draft: String
    @State private var copied = false

    private var ready: Bool { !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    private var canConnect: Bool { row.canCheckAgy && !hub.snapshot.demo }
    private var canReply: Bool { row.editable && !hub.snapshot.demo }
    private var copyOnly: Bool { !canConnect && !canReply && !row.verifying }
    private var title: String {
        if row.checkingReply { return "发送" }
        if canReply { return "继续原会话" }
        return copied ? "已复制" : "复制草稿"
    }

    private func copy() {
        copied = hub.copyAgyDraft(row.key)
    }

    private var actions: some View {
        HStack(spacing: 10) {
            if !copyOnly {
                Button(copied ? "已复制" : "复制草稿") { copy() }.disabled(!ready)
            }
            if row.agyOrigin == "app" && !hub.snapshot.demo {
                Button("设置原会话回复") { hub.openConnectionSettings() }
            } else if !hub.canCreateAgy(row) && !row.verifying {
                Button("查看接入") { hub.usageAnchor = row.agent; hub.open(.usage) }
            }
            Spacer(minLength: 2)

        }
        .buttonStyle(.plain).foregroundColor(.sky).font(.system(size: 12, weight: .medium))
        .frame(minHeight: 25)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if !row.guidance.isEmpty && row.guidance != hub.message && (!row.editable ||
                row.verifyError?.isEmpty == false || row.delivery != nil || row.verifying) {
                Text(row.guidance).foregroundColor(row.verifyError?.isEmpty == false ? .honey : .dim)
                    .font(.system(size: 12)).lineLimit(2).help(row.guidance).textSelection(.enabled)
            }
            if !copyOnly || (row.agyOrigin == "app" && !hub.snapshot.demo) || !hub.canCreateAgy(row) {
                actions
            }
            ReplyEditor(hub: hub, text: $draft, row: row, label: title,
                        valid: ready && (canConnect || row.verifying || copyOnly || canReply),
                        placeholder: copyOnly ? "写好回复后，复制到原窗口…" : "向 Antigravity 发送消息…",
                        busy: hub.awaitingVerification(row)) {
                if canConnect || row.verifying || canReply { hub.submit(row.key) }
                else if copyOnly { copy() }
            }
        }.onChange(of: draft) { _ in copied = false }
    }
}


@MainActor
private struct Detail: View {
    @ObservedObject var hub: HubState
    let key: RequestKey
    @State private var copiedDraft = false
    @State private var confirmZHooks = false
    @State private var zHooksRequested = false
    @AppStorage("chatAvatars") private var avatars = true
    @AppStorage("chatPetAvatar") private var petAvatar = false
    @State private var showIdentity = false
    @State private var showEarlierTurns = false

    private var avatar: ChatAvatar { avatars ? (petAvatar ? .pet : .agent) : .hidden }

    private var draft: Binding<String> {
        Binding(get: { hub.drafts[key] ?? "" }, set: { hub.drafts[key] = $0 })
    }

    @State private var jump = 0
    @State private var source = false
    @State private var copied = false
    @State private var resetCopy: DispatchWorkItem?

    private func reply(_ row: Session) -> String? {
        row.history?.last { $0.role == "assistant" && !$0.text.isEmpty }?.text
    }

    @ViewBuilder private func historyActions(_ row: Session) -> some View {
        if row.pending && row.history?.isEmpty == false {
            Button(showEarlierTurns ? "当前请求" : "历史记录") { showEarlierTurns.toggle() }
        }
        if !row.pending || showEarlierTurns {
            if row.historyMore == true, (row.historyLimit ?? 0) < 256 {
                Button("加载更早的消息") { hub.earlier(row.key) }.disabled(row.historyLoading == true)
            }
            if row.history?.isEmpty == false {
                Button("回到最新消息") { jump += 1 }
                Button(source ? "预览 Markdown" : "显示 Markdown 原文") { source.toggle() }
                Button("复制最近一条回复") { copyMarkdown(row) }.disabled(reply(row) == nil)
                Button("导出回复为 Markdown…") { saveMarkdown(row) }.disabled(reply(row) == nil)
            }
        }
    }

    private func actions(_ row: Session) -> some View {
        Menu {
            if row.nativeKey?.isEmpty == false && !hub.snapshot.demo {
                Button(row.nativeOpen == "pending" ? "打开中…" : "回到原会话") { hub.openOriginal(row) }
                    .disabled(!row.canOpenOriginal)
            }
            Button("会话信息…") { showIdentity = true }
            if hub.canCreateAgy(row) {
                Button("新建独立会话…") { prepareIndependent(row, withContext: false) }
                if row.relay == "agyUnsupported", row.history?.isEmpty == false, row.historyLoading != true {
                    Button("带上下文另建独立会话…") { prepareIndependent(row) }
                }
            }
            Divider()
            Menu("聊天头像") { ChatAvatarPicker() }
            historyActions(row)
            Divider()
            PanelCommands(hub: hub)
        } label: {
            Image(systemName: copied ? "checkmark" : "ellipsis")
                .font(.system(size: 16, weight: .semibold)).frame(width: 32, height: 32)
                .contentShape(Rectangle())
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .help(copied ? "已复制" : "会话操作与设置").accessibilityLabel("更多操作")
        .popover(isPresented: $showIdentity) { metadata(row) }
    }

    private func identity(_ row: Session) -> some View {
        let path = row.cwd.isEmpty ? row.project : row.cwd
        return HStack(spacing: 8) {
            Button { hub.open(.list) } label: {
                Label("会话列表", systemImage: "arrow.left")
            }.buttonStyle(Chip()).fixedSize()
            AgentLogo(agent: row.agent, side: 22)
            VStack(alignment: .leading, spacing: 4) {
                Text(row.panelTitle).font(.system(size: 15, weight: .semibold))
                    .lineLimit(1).truncationMode(.tail).help(row.panelTitle)
                Text(path.isEmpty ? row.agent : row.agent + "  ·  " + path)
                    .font(.system(size: 11)).foregroundColor(.dim).lineLimit(1)
                    .truncationMode(.middle).help(path)
            }
            Spacer(minLength: 0)
            if source && (showEarlierTurns || row.nativeQuestion == nil) {
                Text("原文").font(.caption).foregroundColor(.dim)
            }
            if row.historyLoading == true { ProgressView().controlSize(.small) }
            SessionStatus(item: row, state: hub.visualState(for: row))
            if hub.canCreateAgy(row) && hub.panelWidth >= 670 {
                Button("新建独立会话…") { prepareIndependent(row, withContext: false) }
                    .buttonStyle(Chip()).fixedSize()
            }
            if row.canOpenOriginal && row.nativePending != true && !hub.snapshot.demo && hub.panelWidth >= 565 {
                Button { hub.openOriginal(row) } label: {
                    Label("回到原会话", systemImage: "arrow.up.right")
                }
                .buttonStyle(Chip(fg: .sky)).fixedSize()
                .keyboardShortcut("o", modifiers: .command).help("回到原会话 ⌘O")
            }
            actions(row)
        }
        .frame(height: 56)
        .background {
            if hub.placement == .floating {
                DragSurface(click: {}, moved: { hub.moveHUD(false) })
            }
        }
        .overlay(alignment: .bottom) { Color.hairline.frame(height: 0.5) }
    }

    private func copyMarkdown(_ row: Session) {
        guard let reply = reply(row) else { return }
        let board = NSPasteboard.general
        board.clearContents()
        guard board.setString(reply, forType: .string) else {
            hub.message = "未能写入剪贴板，请选中原文后按 ⌘C。"
            return
        }
        copied = true
        resetCopy?.cancel()
        let reset = DispatchWorkItem { copied = false }
        resetCopy = reset
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.6, execute: reset)
    }

    private func saveMarkdown(_ row: Session) {
        guard let reply = reply(row) else { return }
        NSApp.activate(ignoringOtherApps: true)
        let picker = NSSavePanel()
        picker.title = "保存最近一条回复的 Markdown 原文"
        picker.allowedContentTypes = [UTType(filenameExtension: "md") ?? .plainText]
        picker.isExtensionHidden = false
        picker.nameFieldStringValue = row.agent + "-回复.md"
        defer { hub.activateEditor() }
        guard picker.runModal() == .OK, let url = picker.url else { return }
        do {
            try reply.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            hub.message = "保存失败，" + error.localizedDescription
        }
    }

    private func prepareIndependent(_ row: Session, withContext: Bool = true) {
        guard let directory = hub.chooseAgyFolder(row),
              let text = hub.previewAgy(row, withContext: withContext) else { return }
        showIdentity = false
        hub.review = (row.key, AgyDraft(directory: directory, text: text, withContext: withContext))
    }

    private func metadata(_ row: Session) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            SessionHeader(item: row, showAgent: true)
            Divider()
            Text("会话来源").font(.headline)
            Text(row.sourceId.flatMap { $0.isEmpty ? nil : $0 } ?? row.id)
                .font(.system(size: 12, design: .monospaced)).textSelection(.enabled)
            if !row.cwd.isEmpty {
                Text(row.cwd).textSelection(.enabled)
            }
            if row.tokens > 0 { Text("\(row.tokens.formatted()) tokens").monospacedDigit() }
            if let price = row.reportedCost { Text("会话已上报费用 \(price)").monospacedDigit() }
            if let duration = row.turnDuration { Text("本轮用时 \(duration)").monospacedDigit() }
            if !row.guidance.isEmpty { Text(row.guidance).foregroundColor(.dim).textSelection(.enabled) }
            if row.cwd.hasPrefix("/") && !row.cwd.hasPrefix("//") {
                Button("在访达中显示目录") {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: row.cwd)])
                }
            }
            if row.externalAgy && row.relay == "agyUnsupported" && row.history?.isEmpty == false
                && hub.canCreateAgy(row) && row.historyLoading != true {
                Button("带上下文另建独立会话…") { prepareIndependent(row) }
            }
            if row.removable {
                Button("移出列表") { showIdentity = false; hub.remove(row) }
            }
        }
        .frame(width: 295, alignment: .leading).fixedSize(horizontal: false, vertical: true)
        .padding(17).environment(\.colorScheme, hub.theme.scheme)
    }

    private func chatLine(agent: String, text: String, mine: Bool, context: String? = nil) -> some View {
        let shape = ChatBubble(mine: mine)
        let portrait = avatar.image(for: agent, mine: mine).map {
            Image(nsImage: $0).resizable().scaledToFit()
                .frame(width: ChatAvatar.side, height: ChatAvatar.side)
                .padding(.top, 4).accessibilityHidden(true)
        }
        return HStack(alignment: .top, spacing: ChatAvatar.gap) {
            if !mine { portrait }
            VStack(alignment: .leading, spacing: 5) {
                if let context {
                    Text(context).font(.system(size: 11.5, weight: .semibold)).foregroundColor(.dim)
                }
                Text(text).font(.system(size: 14)).lineSpacing(3)
                    .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    .foregroundColor(mine ? .white : hub.theme.ink)
            }
            .padding(.horizontal, mine ? 13 : 0).padding(.vertical, mine ? 9 : 3)
            .background(mine ? Color(rgb: 0x28282C) : Color.clear, in: shape)
            if mine { portrait }
        }
        .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
        .padding(mine ? .leading : .trailing, mine ? 68 : 36)
    }

    @ViewBuilder private func transcript(_ row: Session) -> some View {
        let user = row.lastUser ?? ""
        let reply = row.lastAssistant ?? ""
        if !user.isEmpty { chatLine(agent: row.agent, text: user, mine: true) }
        if !reply.isEmpty { chatLine(agent: row.agent, text: reply, mine: false) }
        if !row.summary.isEmpty && row.summary != reply && row.summary != user && row.summary != row.guidance {
            if reply.isEmpty || row.pending || row.status == "error" {
                chatLine(agent: row.agent, text: row.summary, mine: false, context: row.pending ? row.statusTitle : nil)
            } else {
                Text(row.summary).foregroundColor(.dim).textSelection(.enabled)
            }
        }
        if !row.detail.isEmpty && (row.status == "approval" ||
            (row.detail != row.summary && row.detail != reply && row.detail != row.guidance &&
             !row.detail.hasPrefix("会话 #") && !row.detail.hasPrefix("本机日志 ·"))) {
            Text(row.detail).font(.system(size: 13, design: row.status == "approval" ? .monospaced : .default))
                .lineSpacing(2).fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }
        if row.status == "question" && !row.readonly {
            ForEach(row.options.indices, id: \.self) { index in
                let selected = hub.choices[key] == index
                Button {
                    if selected { hub.choices.removeValue(forKey: key) }
                    else { hub.choices[key] = index }
                } label: {
                    HStack {
                        Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                        Text(row.options[index]).fixedSize(horizontal: false, vertical: true)
                            .multilineTextAlignment(.leading)
                        Spacer()
                    }
                }.buttonStyle(Chip(fg: selected ? .sky : .primary,
                                   bg: selected ? Color.sky.opacity(0.13) : Color.primary.opacity(0.07)))
            }
        }
    }

    private func compose(_ row: Session) -> some View {
        let checking = row.checkingReply
        let eligible = checking ? !draft.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty :
            hub.answer(for: row) != nil
        let label = row.status == "question" ? "提交回答" : (checking ? "发送" : row.replyTitle)
        return ReplyEditor(hub: hub, text: draft, row: row, label: label, valid: eligible,
                           placeholder: row.status == "running" ? "补充指令…" : "向 \(row.agent) 发送消息…",
                           busy: hub.awaitingVerification(row)) {
            hub.submit(key)
        }
    }

    @discardableResult
    private func copyZDraft(_ previous: Session) -> Bool {
        guard !hub.snapshot.demo, let row = hub.focusedConversation, row.key == key,
              row.sameConversation(as: previous), row.localZCode, row.readonly,
              !row.sendingDesktop, !row.zQueued, row.nativePending != true,
              row.nativeKey == previous.nativeKey else { return false }
        let value = draft.wrappedValue
        guard !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        let board = NSPasteboard.general
        board.clearContents()
        copiedDraft = board.setString(value, forType: .string)
        if !copiedDraft { hub.message = "未能复制草稿，请手动复制。" }
        return copiedDraft
    }

    @ViewBuilder private func zcodeLinks(_ row: Session, ready: Bool) -> some View {
        let desktop = hub.snapshot.desktop
        let installed = desktop?.zReviewInstalled == true
        HStack(spacing: 13) {
            if ready {
                Button(row.canOpenOriginal ? "复制并回到原任务 ↗" : "复制并切回 ZCode ↗") {
                    if copyZDraft(row) { hub.returnToZCode(row) }
                }
                .disabled(row.nativeOpen == "pending")
                .help("复制到剪贴板，切换后请核对原任务并粘贴发送。")
            } else {
                Text("本机记录 · 只读").foregroundColor(.dim)
            }
            Spacer(minLength: 0)
            if !installed {
                Button(desktop?.zReviewLegacy == true ? "启用本轮补充…" : "启用免插件…") {
                    confirmZHooks = true
                }.disabled(hub.configuringDesktop)
                .help("启用问答、单次审批和本轮补充。")
            }
            Menu {
                if ready {
                    Button("复制并打开官方远控…") {
                        if copyZDraft(row) { hub.openZCodeRemote() }
                    }
                }
                Button("打开官方远控…") { hub.openZCodeRemote() }
                if desktop?.zcodeConnected == true {
                    Button("重新核对") { _ = hub.perform("desktopRecheck", ["id": row.id]) }
                }
                Button("接入设置…") { hub.openConnectionSettings() }
            } label: {
                Image(systemName: "ellipsis.circle").font(.system(size: 15))
            }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
            .accessibilityLabel("官方远控与接入设置")
        }
        .buttonStyle(.plain).font(.system(size: 12)).foregroundColor(.sky)
    }

    private func zcodeDraft(_ row: Session) -> some View {
        let ready = !draft.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return VStack(alignment: .leading, spacing: 7) {
            if confirmZHooks && hub.snapshot.desktop?.zReviewInstalled != true {
                Text("启用问答、单次审批和本轮补充？将备份并更新 ~/.zcode/cli/config.json。空闲任务仍需在原端发送。")
                    .font(.system(size: 12)).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                HStack {
                    Button("取消") { confirmZHooks = false }.buttonStyle(Chip())
                    Button("启用免插件接入") {
                        guard hub.focusedConversation?.key == key, !hub.snapshot.demo,
                              !hub.configuringDesktop, hub.snapshot.desktop?.zReviewInstalled != true else { return }
                        confirmZHooks = false
                        zHooksRequested = true
                        hub.configureDesktop("installZReview")
                    }.buttonStyle(Chip(fg: .sky)).disabled(hub.configuringDesktop)
                }
            } else {
                if zHooksRequested && (hub.configuringDesktop || !hub.setupNotice.isEmpty) {
                    Text(hub.configuringDesktop ? "正在配置…" : hub.setupNotice)
                        .font(.system(size: 12)).foregroundColor(.dim).lineLimit(3).help(hub.setupNotice)
                } else if row.deliveryHint?.isEmpty == false || row.verifyError?.isEmpty == false ||
                            hub.snapshot.desktop?.zcodeConnected == true || hub.snapshot.desktop?.zcodeInline == true {
                    Text(row.guidance).foregroundColor(.dim).font(.system(size: 12)).lineLimit(2).help(row.guidance)
                }
                zcodeLinks(row, ready: ready)
            }
            ReplyEditor(hub: hub, text: draft, row: row, label: copiedDraft ? "已复制" : "复制草稿",
                        valid: ready, placeholder: "写草稿，切回 ZCode 后在原任务粘贴…", busy: false) {
                _ = copyZDraft(row)
            }.onChange(of: draft.wrappedValue) { _ in copiedDraft = false }
        }
    }

    @ViewBuilder private func controls(_ row: Session) -> some View {
        if row.nativePending == true {
            VStack(alignment: .leading, spacing: 7) {
                Text(row.guidance).foregroundColor(.honey).font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    if row.canOpenOriginal && !hub.snapshot.demo {
                        Button("回到原会话作答") { hub.openOriginal(row) }
                            .keyboardShortcut("o", modifiers: .command)
                            .buttonStyle(Chip(fg: .white, bg: .actionBlue))
                    }
                    if row.nativeQuestion != nil && (showEarlierTurns || row.history?.isEmpty == false) {
                        Button(showEarlierTurns ? "返回当前请求" : "历史记录") { showEarlierTurns.toggle() }
                            .buttonStyle(Chip(fg: .sky))
                    }
                    Button("问答接入设置") { hub.openConnectionSettings() }.buttonStyle(Chip())
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        } else if row.zQueued {
            HStack {
                Label("已暂存，等待本轮结束", systemImage: "clock").foregroundColor(.dim)
                Spacer()
                Button("取消排队") { hub.cancelQueue(key) }.buttonStyle(Chip(fg: .coral))
            }.help(row.guidance)
        } else if row.sendingDesktop {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(row.guidance).foregroundColor(.dim).lineLimit(2).help(row.guidance)
                Spacer()
            }.frame(minHeight: 38)
        } else if row.localZCode && row.readonly && !hub.snapshot.demo {
            zcodeDraft(row)
        } else if row.externalAgy {
            AgyComposer(hub: hub, row: row, draft: draft)
        } else if row.relay == "queued" {
            HStack {
                Label(row.guidance, systemImage: "clock").foregroundColor(.honey)
                Spacer()
                Button("取消排队") { hub.cancelQueue(key) }.buttonStyle(Chip(fg: .coral))
            }
        } else if !row.readonly && row.status == "approval" {
            if row.interactive {
                HStack {
                    Text("请先核对操作对象、参数和期限。").foregroundColor(.honey)
                    Spacer()
                    Button("核对并审批") { hub.openSession(row) }
                        .modifier(HubPrimary())
                }
            } else {
                Text("审批信息不完整，请在原客户端核对。").foregroundColor(.honey)
            }
        } else if row.status == "question" && row.interactive {
            HStack(alignment: .bottom) {
                Button("查看问卷") { hub.openSession(row) }.buttonStyle(Chip()).fixedSize()
                if row.editable && hub.choices[key] == nil {
                    compose(row)
                } else if !row.options.isEmpty {
                    if hub.choices[key] != nil && hub.drafts[key]?.isEmpty == false {
                        Text("取消选项可恢复草稿。").foregroundColor(.dim)
                    }
                    Spacer()
                    Button("提交回答") { hub.submit(key) }
                        .modifier(HubPrimary())
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(hub.answer(for: row) == nil)
                }
            }
        } else if row.relay == "sending" || (row.relay == "delivered" && !row.editable) {
            HStack {
                if row.relay == "sending" { ProgressView().controlSize(.small) }
                else { Image(systemName: "checkmark.circle.fill").foregroundColor(.success) }
                Text(row.guidance).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                Spacer()
            }
        } else {
            if !row.guidance.isEmpty && row.guidance != hub.message &&
                (row.verifyError?.isEmpty == false || row.delivery == "unknown" || row.delivery == "rejected" ||
                 (!row.checkingReply && !row.editable) || row.zSupplement) {
                Text(row.guidance).font(.system(size: 12))
                    .foregroundColor(row.delivery == "accepted" ? .success :
                        (row.verifyError?.isEmpty == false || row.delivery == "unknown" || row.delivery == "rejected" ? .honey : .dim))
                    .lineLimit(3).help(row.guidance).textSelection(.enabled)
            }
            if row.readonly && !row.checkingReply {
                HStack(spacing: 12) {
                    if row.readonly && (row.agent == "ZCode" || row.agyOrigin == "app") && !hub.snapshot.demo {
                        if row.agent == "ZCode" && hub.snapshot.desktop?.zcodeConnected == true {
                            Button("重新核对") { _ = hub.perform("desktopRecheck", ["id": row.id]) }
                        }
                        Button("设置原会话回复") { hub.openConnectionSettings() }
                    } else if row.readonly {
                        Button("检查接入状态") {
                            hub.usageAnchor = row.agent
                            hub.open(.usage)
                        }
                    }
                    Spacer()
                }.buttonStyle(.plain).foregroundColor(.sky).font(.system(size: 12)).frame(minHeight: 26)
            }
            if row.editable || row.checkingReply {
                compose(row)
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let row = hub.snapshot.find(key) {
                if let review = hub.review, review.key == key, row.externalAgy {
                    AgyReview(hub: hub, row: row, draft: review.draft) {
                        hub.review = nil
                    }.id(key)
                } else {
                    identity(row)
                    if let hint = row.nativeHint, !hint.isEmpty {
                        Text(hint).font(.system(size: 12)).lineLimit(2).help(hint)
                            .foregroundColor(row.nativeOpen == "accepted" ? .success : .honey)
                            .padding(.horizontal, 8).padding(.bottom, 7)
                    }
                    HStack(alignment: .top, spacing: 15) {
                        if !showEarlierTurns, let question = row.nativeQuestion {
                            ScrollView {
                                chatLine(agent: row.agent, text: question, mine: false)
                                    .padding(.horizontal, 8).padding(.vertical, 10)
                            }
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                        } else if showEarlierTurns || (row.nativePending == true && row.history?.isEmpty == false) ||
                            (!row.pending && (row.externalAgy || row.originalDesktop || row.history?.isEmpty == false)) {
                            ConversationPane(hub: hub, row: row, avatar: avatar, jump: jump &+ hub.replyScroll, source: source)
                        } else {
                            ScrollView {
                                VStack(alignment: .leading, spacing: 14) {
                                    transcript(row)
                                }.frame(maxWidth: .infinity, alignment: .leading)
                                 .padding(.horizontal, 8).padding(.vertical, 10)
                            }
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                        }
                    }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    VStack(alignment: .leading, spacing: 7) {
                        if showEarlierTurns && row.pending && row.nativeQuestion == nil {
                            Button("返回当前请求") { showEarlierTurns = false }.buttonStyle(Chip(fg: .sky))
                        } else {
                            controls(row)
                        }
                    }.padding(.horizontal, 4).padding(.top, 9).padding(.bottom, 14)
                }
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        Label("此请求已更新或失效", systemImage: "exclamationmark.circle")
                            .font(.headline).foregroundColor(.honey)
                        if let old = hub.drafts[key], !old.isEmpty {
                            Text("原草稿仅供复制。").foregroundColor(.dim)
                            Text(old).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                        }
                        if let fresh = hub.replacementPrompt(key) {
                            Button("查看当前请求") { hub.openSession(fresh) }
                                .modifier(HubPrimary())
                        }
                        Button("返回会话列表") { hub.open(.list) }.buttonStyle(Chip())
                    }.padding(12)
                }
            }
        }
        .onDisappear {
            resetCopy?.cancel()
        }
        .onChange(of: key) { _ in
            copied = false
            copiedDraft = false
            confirmZHooks = false
            zHooksRequested = false
            showEarlierTurns = false
            showIdentity = false
        }
    }
}

private struct PeriodMeter: View {
    let title: String
    let value: QuotaReading?
    let reset: Double?

    var body: some View {
        VStack(spacing: 5) {
            HStack(spacing: 5) {
                Text(title).foregroundColor(.dim).lineLimit(1)
                Spacer(minLength: 0)
                Text(value?.text ?? "—").fontWeight(.semibold)
                if let next = AgentInfo.time(value == nil ? nil : reset) {
                    Text("· \(next) 重置").lineLimit(1).minimumScaleFactor(0.82)
                }
            }
            .font(.system(size: 11.5)).monospacedDigit().foregroundColor(readingTint(value))
            GeometryReader { rect in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color.primary.opacity(0.10))
                    if let percent = value?.percent, percent > 0 {
                        Capsule().fill(readingTint(value))
                            .frame(width: rect.size.width * CGFloat(percent) / 100)
                    }
                }
            }.frame(height: 4)
        }
        .accessibilityElement(children: .combine)
    }
}

@MainActor
private struct AgentUsage: View {
    @ObservedObject var hub: HubState
    let item: AgentInfo
    @State private var more = false

    private var heading: some View {
        let active = hub.snapshot.refreshingAll == true || hub.snapshot.refreshingAgent == item.agent
        let badgeTint: Color = hub.snapshot.demo ? .honey : (item.available == true ? .success : .dim)
        return HStack(spacing: 6) {
            Button { hub.openList(item.agent) } label: {
                HStack(spacing: 6) {
                    AgentLogo(agent: item.agent, side: 18)
                    Text(item.agent).font(.system(size: 14, weight: .semibold))
                    Image(systemName: "chevron.right").font(.system(size: 9)).foregroundColor(.muted)
                }
            }.buttonStyle(.plain).help("查看 \(item.agent) 会话")
            Text(hub.snapshot.demo ? "演示" : (active ? "刷新中…" : item.subtitle))
                .font(.system(size: 10.5, weight: .semibold)).foregroundColor(badgeTint)
                .padding(.horizontal, 7).padding(.vertical, 2)
                .background(badgeTint.opacity(0.14), in: Capsule())
                .overlay(Capsule().strokeBorder(badgeTint.opacity(0.35), lineWidth: 0.8))
                .lineLimit(1).minimumScaleFactor(0.85)
            Spacer(minLength: 2)
            if item.canStart == true && !hub.snapshot.demo {
                Tool(system: "plus.bubble", text: "新建 \(item.agent) 会话") {
                    hub.selectedAgent = item.agent
                    hub.open(.start)
                }
            }
            if !hub.snapshot.demo && AgentInfo.names.contains(item.agent) {
                Tool(system: "arrow.clockwise", text: "仅刷新 \(item.agent) 用量", active: active) {
                    hub.refreshUsage(item.agent)
                }.disabled(active)
            }
            Tool(system: "info.circle", text: "查看 \(item.agent) 读数来源和接入提示", active: more) {
                more.toggle()
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            heading
            if item.primary != nil || item.secondary != nil {
                PeriodMeter(title: item.shortPeriod, value: item.primary, reset: item.resetAt)
                PeriodMeter(title: item.longPeriod, value: item.secondary, reset: item.weeklyResetAt)
            }
            HStack(spacing: 7) {
                if let price = item.price { Text(price).monospacedDigit() }
                if let source = item.source, !source.isEmpty { Text(source).lineLimit(1) }
                if let at = AgentInfo.time(item.updatedAt) {
                    Text("\(at) 更新").lineLimit(1).minimumScaleFactor(0.88)
                }
                Spacer(minLength: 0)
                if let tokens = item.tokens, tokens > 0 {
                    Text("\(tokens.formatted()) tokens").monospacedDigit().fixedSize()
                }
            }.font(.system(size: 11)).foregroundColor(.dim)
            if let detail = item.detail, more || item.leading == nil {
                Text(detail).foregroundColor(.sky).font(.system(size: 12)).monospacedDigit()
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let error = item.usageError, !error.isEmpty {
                Text(error).foregroundColor(.honey).font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if more || (item.primary == nil && item.secondary == nil && item.price == nil) {
                if let hint = item.hint, !hint.isEmpty {
                    Text(hint).foregroundColor(.dim).font(.system(size: 12))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .frame(maxWidth: .infinity, minHeight: 104, alignment: .topLeading)
        .padding(12)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
            .strokeBorder(hub.usageAnchor == item.agent ? Color.sky.opacity(0.5) : Color.hairline, lineWidth: 0.9))
    }
}

// This compares actual session readings, not a fabricated account time series.
@MainActor
private struct TokenBreakdown: View {
    @ObservedObject var hub: HubState
    @State private var hovered: String?
    private func bar(_ row: Session, peak: Double) -> some View {
        let amount = Double(row.tokens) / peak
        return Button {
            hub.openSession(row)
        } label: {
            HStack(spacing: 7) {
                AgentLogo(agent: row.agent, side: 15)
                Text(row.project.isEmpty ? row.agent : row.project).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 0)
                GeometryReader { g in
                    Capsule().fill(row.agentTint).frame(width: amount > 0 ? max(2, g.size.width * CGFloat(amount)) : 0)
                }.frame(width: 84, height: 4)
                Text(row.tokens > 0 ? row.tokens.formatted() : "—").monospacedDigit()
                    .frame(width: 101, alignment: .trailing)
            }.font(.system(size: 12)).foregroundColor(hovered == row.id ? .primary : .dim)
                .frame(minHeight: 28).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { inside in hovered = inside ? row.id : nil }
        .help("\(row.agent) · #\(row.threadTag) · \(row.cwd)")
    }
    var body: some View {
        let rows = hub.snapshot.sorted
        let peak = max(1, Double(rows.map(\.tokens).max() ?? 0))
        return LazyVStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("会话 Token").font(.headline)
                Spacer()
                Label("\(hub.snapshot.running)", systemImage: "waveform")
                    .font(.system(size: 12)).foregroundColor(.actionBlue)
                    .accessibilityLabel("活跃任务 \(hub.snapshot.running) 项")
            }.padding(.bottom, 6)
            ForEach(rows) { row in bar(row, peak: peak) }
        }.padding(.vertical, 10).padding(.horizontal, 9)
    }
}

@MainActor
private struct UsageView: View {
    @ObservedObject var hub: HubState
    @State private var warningsOnly = false
    private var accounts: [AgentInfo] {
        // Usage and connection diagnostics remain accessible even when
        // an agent has no active sessions to place on the island.
        hub.snapshot.agents + hub.snapshot.visibleAgents.filter { !AgentInfo.names.contains($0.agent) }
    }
    private var warnings: [AgentInfo] {
        accounts.filter { $0.leading?.lowRemaining != nil }
    }
    private var accountList: some View {
        ScrollViewReader { scroller in
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 10) {
                        Label("额度预警 \(warnings.count)", systemImage: "exclamationmark.triangle")
                            .foregroundColor(warnings.isEmpty ? .dim : .honey)
                        Text("≤ 25% 偏低 · ≤ 10% 紧张").foregroundColor(.muted)
                        Spacer()
                        Toggle("仅看预警", isOn: $warningsOnly).toggleStyle(.switch).controlSize(.small)
                    }
                    .font(.system(size: 12, weight: .medium)).padding(.horizontal, 6).padding(.vertical, 7)
                    if warningsOnly && warnings.isEmpty {
                        Text("目前没有额度预警").foregroundColor(.dim).padding(16)
                    }
                    let visibleCount = warningsOnly ? warnings.count : accounts.count
                    let minimum: CGFloat = visibleCount == 4 && hub.panelWidth >= 660 ? 275 : 236
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: minimum), spacing: 10, alignment: .top)], spacing: 10) {
                        ForEach(warningsOnly ? warnings : accounts) { item in
                            AgentUsage(hub: hub, item: item).id(item.agent)
                        }
                    }
                    if !warningsOnly && !hub.snapshot.sorted.isEmpty { TokenBreakdown(hub: hub) }
                }.padding(.horizontal, 6).padding(.bottom, 10)
            }
            .onAppear {
                if let agent = hub.usageAnchor { scroller.scrollTo(agent, anchor: .top) }
            }
            .onChange(of: hub.usageAnchor) { agent in
                if let agent { scroller.scrollTo(agent, anchor: .top) }
            }
        }
    }
    var body: some View {
        VStack(spacing: 4) {
            if !hub.snapshot.demo {
                HStack {
                    Label(hub.snapshot.watching ? "本机观察已开启" : "本机观察已关闭",
                          systemImage: hub.snapshot.watching ? "checkmark.circle.fill" : "circle")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundColor(hub.snapshot.watching ? Color.success : .dim)
                        .help("横线表示暂无数据。Token 仅包含本机记录。")
                    Spacer()
                    if !hub.snapshot.watching {
                        Button("开启本机观察") { _ = hub.perform("watch", ["enabled": true]) }
                            .buttonStyle(Chip(fg: .sky))
                    }
                    Button("刷新全部") { hub.refreshUsage() }
                        .disabled(hub.snapshot.refreshingAll == true)
                        .modifier(HubPrimary())
                        .keyboardShortcut("r", modifiers: .command)
                }.padding(.horizontal, 9).padding(.top, 7)
            }
            accountList
        }
    }
}

@MainActor
private struct DesktopSetup: View {
    @ObservedObject var hub: HubState
    @State private var requestedAction: String?
    @State private var copied = false

    private var desktop: Snapshot.Desktop? { hub.snapshot.desktop }
    private var folder: String {
        hub.zcodeExport.isEmpty ? (desktop?.zcodePath ?? "") : hub.zcodeExport
    }

    private func header(_ agent: String, connected: Bool, installed: Bool = false) -> some View {
        HStack(spacing: 7) {
            AgentLogo(agent: agent, side: 17)
            Text(agent).fontWeight(.medium)
            Text(connected ? "已连接" : (installed ? "已安装，等待连接" : "未连接"))
                .font(.system(size: 11)).foregroundColor(connected ? .success : .dim)
            Spacer()
        }
    }

    private var antigravity: some View {
        let installed = desktop?.agyInstalled == true
        return VStack(alignment: .leading, spacing: 7) {
            HStack {
                header("Antigravity App", connected: desktop?.agyConnected == true, installed: installed)
                if installed && desktop?.agyConnected != true {
                    Button("重新绑定…") { requestedAction = "installAgy" }.buttonStyle(Chip(fg: .sky))
                }
                Button(installed ? "移除扩展…" : "启用扩展…") {
                    requestedAction = installed ? "removeAgy" : "installAgy"
                }.buttonStyle(Chip(fg: installed ? .coral : .sky))
            }
            Text(desktop?.agyHint ?? "更改后请重启 Antigravity App。独立 IDE 不支持此方式。")
                .foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func reviewRow(_ label: String, _ enabled: Bool, _ key: String) -> some View {
        HStack {
            Text(label).fontWeight(.medium)
            Text(enabled ? "已配置" : "未配置").font(.system(size: 11))
                .foregroundColor(enabled ? .success : .dim)
            Spacer()
            Button(enabled ? "移除…" : "启用…") {
                requestedAction = (enabled ? "remove" : "install") + key
            }.buttonStyle(Chip(fg: enabled ? .coral : .sky))
        }
    }

    private var codexStatus: String {
        switch desktop?.codexLive {
        case "connected": return "实时通道已连接，可回答已同步的问卷。"
        case "connecting": return "正在连接 Codex 本机共享服务…"
        case "unavailable": return "共享服务不可用，正在自动重试。请在 Codex 原会话回答。"
        default: return "开启本机观察后自动连接 Codex 共享服务。"
        }
    }

    private var review: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("问答接入").font(.headline)
            HStack(alignment: .top, spacing: 9) {
                AgentLogo(agent: "Codex", side: 22)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Codex 桌面端").fontWeight(.medium)
                    Text(codexStatus).font(.callout).foregroundColor(.dim)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                Circle().fill(desktop?.codexLive == "connected" ? Color.success : Color.honey)
                    .frame(width: 8, height: 8).padding(.top, 4)
            }.padding(12).background(Color.card, in: RoundedRectangle(cornerRadius: 12))
            reviewRow("反重力问答和命令复核", desktop?.agyReviewInstalled == true, "AgyReview")
            if let config = desktop?.codexHookConfig, !config.isEmpty {
                HStack {
                    Text("Codex 单次审批").fontWeight(.medium)
                    Spacer()
                    Button("复制审批配置") {
                        let board = NSPasteboard.general
                        board.clearContents()
                        hub.message = board.setString(config, forType: .string) ? "已复制 Codex 审批配置，请在原客户端手动配置。" : "复制失败"
                    }.buttonStyle(Chip(fg: .sky))
                }
            }
            Text("自动弹出可处理的提问和审批。收起会保留待办，只有支持跳过的问卷才会显示跳过操作。")
                .foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var zcode: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack {
                AgentLogo(agent: "ZCode", side: 17)
                Text("ZCode").fontWeight(.semibold)
                Spacer()
                Button("官方远控 ↗") { hub.openZCodeRemote() }
                    .buttonStyle(Chip(fg: .sky))
                    .help("在 ZCode 中开启远控，登录同一账号后选择电脑和任务。")
            }
            if desktop?.zReviewLegacy == true {
                HStack {
                    Text("本机问答已配置").foregroundColor(.dim)
                    Spacer()
                    Button("启用本轮补充…") { requestedAction = "installZReview" }.buttonStyle(Chip(fg: .sky))
                    Button("移除…") { requestedAction = "removeZReview" }.buttonStyle(Chip(fg: .coral))
                }
            } else {
                reviewRow("免插件 · 问答、审批与本轮补充", desktop?.zReviewInstalled == true, "ZReview")
            }
            Text("本机观察可直接读取新消息。追加指令会在本轮结束时交给 ZCode。空闲时可复制草稿并切回原端。")
                .foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
            HStack {
                Text("即时回复扩展").fontWeight(.medium)
                Text(desktop?.zcodeConnected == true ? "已连接" : (desktop?.zcodeInline == true ? "待连接" : "可选"))
                    .font(.system(size: 11)).foregroundColor(desktop?.zcodeConnected == true ? .success : .dim)
                Spacer()
                Button("手动导出…") { requestedAction = "exportZcode" }.buttonStyle(Chip())
                if desktop?.zcodeInline == true {
                    Button("移除扩展…") { requestedAction = "removeZInline" }.buttonStyle(Chip(fg: .coral))
                } else if desktop?.zcodeConnected != true {
                    Button("添加扩展…") { requestedAction = "installZInline" }.buttonStyle(Chip(fg: .sky))
                }
            }
            if let hint = desktop?.zcodeHint {
                Text(hint).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
            }
            if folder.hasPrefix("/"), !folder.hasPrefix("//") {
                HStack(spacing: 7) {
                    Text(folder).lineLimit(1).truncationMode(.middle).help(folder).textSelection(.enabled)
                    Spacer(minLength: 1)
                    Tool(system: copied ? "checkmark" : "doc.on.doc", text: "复制插件目录") {
                        let board = NSPasteboard.general
                        board.clearContents()
                        copied = board.setString(folder, forType: .string)
                        if !copied { hub.message = "未能复制，请手动选取目录。" }
                    }
                    Tool(system: "folder", text: "在访达中打开插件目录") {
                        if !NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: folder) {
                            hub.message = "无法打开目录，请重新导出扩展。"
                        }
                    }
                }.font(.system(size: 11, design: .monospaced))
            }
        }
    }

    private func confirm(_ action: String) -> some View {
        let question: String
        let button: String
        switch action {
        case "installAgyReview":
            question = "启用反重力问答和命令复核？将备份并更新用户 hooks.json 和 mcp_config.json。App、CLI、IDE 的普通命令将在执行前弹出复核卡。原客户端调用 agenthub_ask 时可直接作答，内置问卷仍由原客户端作答。请重启原客户端。"
            button = "确认启用"
        case "removeAgyReview":
            question = "移除反重力 hooks.json 和 mcp_config.json 中的 AgentHub 问答和命令复核配置？重启原客户端后生效。"
            button = "确认移除"
        case "installZReview":
            question = "启用 ZCode 免插件接入？将备份并更新 ~/.zcode/cli/config.json，接收问答、单次审批和本轮补充请求。在原任务中输入 /reload 或重启 ZCode 后生效。"
            button = "确认启用"
        case "removeZReview":
            question = "移除 ZCode 本机问答、审批和补充消息接入？未交接的补充将取消，重启 ZCode 后生效。"
            button = "确认移除"
        case "installZInline":
            question = "添加即时回复扩展？将备份 ZCode 配置并登记本地扩展目录。重启 ZCode 后，请确认激活并授权会话读写。已从市场安装时请勿重复添加。"
            button = "确认添加"
        case "removeZInline":
            question = "移除 AgentHub 登记的 ZCode 本地扩展目录？免插件接入与已有会话不受影响。重启 ZCode 后生效。"
            button = "确认移除"
        case "installAgy":
            question = "允许 AgentHub 写入本机 Sidecar 配置，并在 Antigravity App 中启用原会话回复？"
            button = "确认启用"
        case "removeAgy":
            question = "移除 AgentHub 的 Sidecar 配置？这会停用原会话回复，保留原聊天记录。"
            button = "确认移除"
        default:
            question = "将 AgentHub 扩展导出至本机供 ZCode 安装？安装和授权需在 ZCode 内完成。"
            button = "确认导出"
        }
        return VStack(alignment: .leading, spacing: 8) {
            Text(question).foregroundColor(.honey).fixedSize(horizontal: false, vertical: true)
            HStack {
                Button("取消") { requestedAction = nil }.buttonStyle(Chip())
                Spacer()
                Button(button) {
                    requestedAction = nil
                    copied = false
                    hub.configureDesktop(action)
                }.buttonStyle(Chip(fg: .onAccent, bg: action.hasPrefix("remove") ? .coral : .success))
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack {
                Text("原会话回复").font(.headline)
                if let version = desktop?.version { Text("v" + version).foregroundColor(.dim) }
                Spacer()
                if let note = desktop?.diagnosis {
                    Button("复制连接诊断") {
                        let board = NSPasteboard.general
                        board.clearContents()
                        hub.message = board.setString(note, forType: .string) ? "已复制连接诊断" : "复制失败"
                    }.buttonStyle(Chip(fg: .sky))
                }
            }
            if !hub.snapshot.watching {
                Text("使用前请开启本机观察。").foregroundColor(.honey)
            }
            if let requestedAction {
                confirm(requestedAction)
            } else {
                antigravity
                Divider()
                zcode
                Divider()
                review
            }
            if hub.configuringDesktop {
                ProgressView().controlSize(.small)
            } else if !hub.setupNotice.isEmpty {
                Text(hub.setupNotice).foregroundColor(.sky).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .font(.system(size: 12)).padding(12)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous)
            .strokeBorder(Color.hairline, lineWidth: 0.9))
        .disabled(hub.configuringDesktop)
    }
}

@MainActor
struct SettingsPane: View {
    @ObservedObject var hub: HubState
    @State private var hovered: Int?
    private let pages: [(name: String, symbol: String, color: UInt32)] = [
        ("通用", "gearshape.fill", 0x636366),
        ("外观与动效", "sparkles", 0x0A84FF),
        ("通知与声音", "music.note", 0x30D158),
        ("桌面宠物", "pawprint.fill", 0xFF9F0A),
        ("会话与问答接入", "bolt.fill", 0xBF5AF2),
        ("快捷键与关于", "command", 0x5E5CE6)
    ]
    private var section: Int { pages.indices.contains(hub.settingsSection) ? hub.settingsSection : 0 }

    private func tab(_ i: Int) -> some View {
        let page = pages[i]
        let selected = section == i
        let fill = selected ? Color.actionBlue : (hovered == i ? Color.white.opacity(0.07) : .clear)
        return Button { hub.settingsSection = i } label: {
            HStack(spacing: 9) {
                Image(systemName: page.symbol)
                    .font(.system(size: 12, weight: .semibold))
                    .symbolRenderingMode(.monochrome).foregroundColor(.white)
                    .frame(width: 22, height: 22)
                    .background(Color(rgb: page.color), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    .accessibilityHidden(true)
                Text(page.name).font(.system(size: 12.5, weight: selected ? .semibold : .regular))
                    .foregroundColor(selected ? .white : hub.theme.ink)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8).frame(height: 34)
            .background(fill, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .onHover { inside in
            if inside { hovered = i } else if hovered == i { hovered = nil }
        }
    }

    private var sidebar: some View {
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        let demo = hub.snapshot.demo
        let observing = hub.snapshot.watching
        return VStack(spacing: 2) {
            // The top-left area belongs to the NSWindow's standard controls.
            Text("设置").font(.system(size: 10.5, weight: .medium)).foregroundColor(.muted)
                .padding(.trailing, 6).frame(maxWidth: .infinity, minHeight: 38, alignment: .trailing)
            ForEach(pages.indices, id: \.self) { i in tab(i) }
            Spacer(minLength: 12)
            HStack(spacing: 7) {
                Circle().fill(demo ? Color.honey : (observing ? Color.success : Color.muted))
                    .frame(width: 7, height: 7).accessibilityHidden(true)
                Text(demo ? "演示模式" : (observing ? "本机观察已开启" : "本机观察已关闭"))
                Spacer()
                if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                    Text("v" + version).monospacedDigit().foregroundColor(.muted)
                }
            }
            .font(.system(size: 11)).foregroundColor(.dim)
            .padding(.top, 12).overlay(alignment: .top) { Color.hairline.frame(height: 1) }
            .padding(.horizontal, 8).padding(.bottom, 14)
        }
        .padding(.horizontal, 8).frame(width: 210)
        .background(Color(rgb: hub.theme == .oled ? 0x0A0A0F : 0x222227), in: shape)
        .overlay(shape.strokeBorder(Color.hairline, lineWidth: 1))
        .padding(.vertical, 10).padding(.leading, 10)
    }

    var body: some View {
        HStack(spacing: 0) {
            sidebar
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text(pages[section].name).font(.system(size: 16, weight: .semibold))
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                }
                .frame(minHeight: 22).padding(.horizontal, 22).padding(.top, 16)
                Preferences(section: section, hub: hub).id(section)
                if !hub.message.isEmpty {
                    Text(hub.message).font(.callout).foregroundColor(.honey)
                        .textSelection(.enabled).padding(.horizontal, 22).padding(.bottom, 14)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minWidth: 680, minHeight: 420)
        .ignoresSafeArea(.container, edges: .top)
        .background(HubSurface(theme: hub.theme).ignoresSafeArea())
        .environment(\.hubButton, hub.theme.controlTint)
        .tint(hub.theme.controlTint)
        .foregroundColor(hub.theme.ink).environment(\.colorScheme, .dark)
    }
}

struct SettingsGroup<Content: View>: View {
    let theme: HubTheme
    let content: Content
    init(_ theme: HubTheme, @ViewBuilder content: () -> Content) {
        self.theme = theme
        self.content = content()
    }
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 11, style: .continuous)
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 14)
            .background(theme.settingsFill, in: shape)
            .overlay(shape.strokeBorder(Color.hairline, lineWidth: 1))
    }
}

extension View {
    func settingRow(first: Bool = false, height: CGFloat = 42) -> some View {
        frame(maxWidth: .infinity, minHeight: height, alignment: .leading)
            .overlay(alignment: .top) {
                if !first { Color.white.opacity(0.075).frame(height: 1) }
            }
    }
}

@MainActor
private struct LoginItemSetting: View {
    @ObservedObject var hub: HubState
    @State private var status = SMAppService.Status.notRegistered
    @State private var problem = ""

    private func refresh() {
        status = SMAppService.mainApp.status
    }

    private func setEnabled(_ enabled: Bool) {
        guard !hub.snapshot.demo else { return }
        problem = ""
        do {
            if enabled { try SMAppService.mainApp.register() }
            else { try SMAppService.mainApp.unregister() }
        } catch {
            problem = "登录项更改失败。\(error.localizedDescription)"
        }
        refresh()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if status == .requiresApproval {
                HStack {
                    Text("登录时打开")
                    Spacer()
                    Text("等待系统授权").font(.callout).foregroundColor(.honey)
                    Button("打开登录项…") { SMAppService.openSystemSettingsLoginItems() }
                        .buttonStyle(.link).disabled(hub.snapshot.demo)
                }
            } else {
                SettingSwitch(title: "登录时打开", isOn: Binding(get: { status == .enabled }, set: { setEnabled($0) }))
                    .disabled(hub.snapshot.demo)
                    .help(hub.snapshot.demo ? "退出演示后可更改登录项。" : "登录 Mac 时自动打开 AgentHub。")
            }
            if !problem.isEmpty {
                Text(problem).font(.callout).foregroundColor(.honey).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 8)
        .onAppear { refresh() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in refresh() }
    }
}

@MainActor
struct StripControls: View {
    @AppStorage("stripAlpha") private var strip = 1.0
    @AppStorage("popupScale") private var popup = 1.0
    @AppStorage("silkIntensity") private var power = 1.3
    @AppStorage("silkWidth") private var width = 1.0
    @AppStorage(SilkSpeed.key) private var speed = SilkSpeed.normal
    @AppStorage("advancedMotion") private var advancedMotion = true
    @AppStorage("contrastBorder") private var contrast = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @StateObject private var preview = RimFlowController()
    @State private var previewState: AgentVisualState = .running
    @AppStorage("cardAlpha") private var card = 1.0
    @ObservedObject var hub: HubState

    private var canPreview: Bool {
        advancedMotion && !reduceMotion && hub.allowsRim
    }

    private func replay(_ state: AgentVisualState) {
        previewState = state
        preview.setState(state, pulseFlow: false, animated: canPreview)
        if canPreview { preview.trigger(.expand, speed: speed) }
    }

    private var previewBar: some View {
        let shell = FluidShellShape(form: .freeFloat, cornerR: 18)
        return HStack(spacing: 12) {
            HStack(spacing: 6) {
                if previewState == .running {
                    ActiveWave()
                } else {
                    Circle().fill(previewState.palette.color).frame(width: 8, height: 8)
                    Text(previewState.palette.label).font(.system(size: 12, weight: .medium))
                }
            }
            .frame(width: 180, height: 36)
            .background(shell.fill(Color.black))
            .overlay { SilkRimView(controller: preview, shell: shell) }
            if !canPreview {
                Text(!advancedMotion ? "高级动画已关闭" : hub.muted ? "专注模式" : "已减少动态效果")
                    .font(.caption).foregroundColor(.dim)
            } else if previewState == .idle {
                Text("空闲时无流光").font(.caption).foregroundColor(.dim)
            } else {
                Button("重播流光") { replay(previewState) }.buttonStyle(.link).foregroundColor(.sky)
            }
        }
        .padding(.vertical, 3)
        .onAppear { replay(previewState) }
        .onChange(of: canPreview) { _ in replay(previewState) }
        .onChange(of: power) { _ in replay(previewState) }
        .onChange(of: width) { _ in replay(previewState) }
        .onChange(of: speed) { value in
            if canPreview { preview.retimePreview(speed: value) }
        }
        .onDisappear { preview.stop() }
    }

    private func previewButton(_ state: AgentVisualState) -> some View {
        let active = previewState == state
        let color = state.palette.color
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return Button { replay(state) } label: {
            HStack(spacing: 5) {
                Circle().fill(color).frame(width: 8, height: 8)
                Text(state.palette.label).font(.system(size: 11.5, weight: active ? .semibold : .regular))
                    .foregroundColor(active ? .white : .dim).lineLimit(1).minimumScaleFactor(0.9)
            }
            .frame(maxWidth: .infinity, minHeight: 26)
            .background(active ? color.opacity(0.12) : .clear, in: shape)
            .overlay(shape.strokeBorder(active ? color.opacity(0.45) : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    private var previewChoices: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("状态与流光预览")
                Spacer(minLength: 8)
                previewBar
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 88), spacing: 5)], spacing: 6) {
                ForEach([AgentVisualState.running, .unread, .question, .pending, .highRisk, .done, .idle], id: \.self) {
                    previewButton($0)
                }
            }
        }.padding(.vertical, 10)
    }

    var body: some View {
        SettingsGroup(hub.theme) {
            SettingSegments(title: "主题材质", selection: Binding(get: { hub.theme }, set: { hub.chooseTheme($0) }),
                            options: HubTheme.allCases.map { ($0, $0.name) }, theme: hub.theme)
                .settingRow(first: true, height: 46)
            SettingSegments(title: "面板边框", selection: $contrast,
                            options: [(false, "零边框"), (true, "增强对比")], theme: hub.theme)
                .settingRow(height: 46)
            SettingSwitch(title: "高级动画", isOn: $advancedMotion)
                .help("展开、切换和收起时播放状态流光，并平滑滚动会话。低功耗或减少动态效果时自动停用。")
                .settingRow()
            SettingSlider(title: "纤丝宽度", value: $width, limits: 0.6...1.6, step: 0.05,
                          readout: String(format: "%.2f×", min(1.6, max(0.6, width))))
                .settingRow()
            SettingSlider(title: "流光强度", value: $power, limits: 0.5...1.6, step: 0.05,
                          readout: String(format: "%.0f%%", min(1.6, max(0.5, power)) * 100))
                .settingRow()
            SettingSlider(title: "流光速度", value: $speed, limits: SilkSpeed.limits, step: 0.05,
                          readout: String(format: "%.0f%%", SilkSpeed.clamped(speed) * 100))
                .help("默认 60%，100% 为原速。仅调整边缘流光，展开和收起速度保持不变。")
                .settingRow()
            previewChoices.settingRow()
        }
        HStack {
            Text("悬浮条、弹窗与聊天").font(.headline)
            Spacer()
            Button("重置滑块") {
                strip = 1
                card = 1
                popup = 1
                power = 1.3
                width = 1
                speed = SilkSpeed.normal
                hub.setAdjustments([.radius: HUDAdjustment.radius.presets[1]])
            }.buttonStyle(.link).foregroundColor(.sky)
                .help("恢复本页所有滑块的默认值。")
        }
        SettingsGroup(hub.theme) {
            SettingSlider(title: "悬浮条不透明度", value: $strip, limits: 0.3...1).settingRow(first: true)
            SettingSlider(title: "面板不透明度", value: $card, limits: 0.6...1).settingRow()
            PopupControls(hub: hub, size: $popup)
            DisplayChoices(hub: hub, section: 3)
        }
    }
}

@MainActor
private struct Preferences: View {
    var section: Int = -1
    @ObservedObject var hub: HubState

    private var general: some View {
        VStack(alignment: .leading, spacing: 12) {
            SettingsGroup(hub.theme) {
                HStack {
                    Text("语言")
                    Spacer()
                    Text("简体中文").foregroundColor(.dim)
                }.settingRow(first: true)
                LoginItemSetting(hub: hub).settingRow()
                SettingSwitch(title: "在 Dock 显示 AgentHub", isOn: Binding(
                    get: { hub.showInDock }, set: { hub.setDockVisible($0) }
                )).help("关闭后仍可点击菜单栏中的水獭图标。").settingRow()
                DisplayChoices(hub: hub, section: 0)
            }
            HStack {
                Text("展开与收起").font(.headline)
                Spacer()
                Button("恢复默认延迟") {
                    hub.setAdjustments([.enter: 70, .leave: 150, .dismiss: 0])
                }.buttonStyle(.link).foregroundColor(.sky)
            }
            SettingsGroup(hub.theme) {
                DisplayChoices(hub: hub, section: 4)
            }
            Text("悬停图标可查看额度，点按可打开对应会话。")
                .font(.system(size: 11)).foregroundColor(.muted)
            SettingsGroup(hub.theme) {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("演示模式")
                        Text("使用示例会话体验问答和审批。")
                            .font(.system(size: 11)).foregroundColor(.muted)
                    }
                    Spacer()
                    Button(hub.snapshot.demo ? "退出演示" : "进入演示") {
                        hub.demonstration(!hub.snapshot.demo)
                    }.buttonStyle(Chip(fg: .sky, bg: Color.actionBlue.opacity(0.12)))
                }.settingRow(first: true, height: 58)
            }
        }
    }

    private func connectionInfo(_ agent: String, _ title: String, _ detail: String) -> some View {
        HStack(spacing: 10) {
            AgentLogo(agent: agent, side: 24).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).fontWeight(.medium)
                Text(detail).font(.system(size: 11.5)).foregroundColor(.dim)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }.padding(.vertical, 11)
    }

    private var connections: some View {
        VStack(alignment: .leading, spacing: 12) {
            SettingsGroup(hub.theme) {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("本机观察")
                        Text("读取本机日志和用量，仅在打开详情时载入聊天记录。")
                            .font(.system(size: 11)).foregroundColor(.muted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer()
                    Toggle("本机观察", isOn: Binding(
                        get: { hub.snapshot.watching },
                        set: { _ = hub.perform("watch", ["enabled": $0]) }
                    )).labelsHidden().controlSize(.small).disabled(hub.snapshot.demo)
                }.padding(.vertical, 10).settingRow(first: true, height: 58)
                if hub.snapshot.demo {
                    HStack {
                        Text("退出演示后可配置本机会话与问答接入。").font(.callout).foregroundColor(.dim)
                        Spacer()
                        Button("退出演示") { hub.demonstration(false) }.buttonStyle(Chip(fg: .sky))
                    }.settingRow(height: 48)
                } else {
                    HStack {
                        Label(hub.hooksReady ? "本机监听已就绪" : "本机监听未启动，请检查其他实例。",
                              systemImage: hub.hooksReady ? "link" : "link.badge.plus")
                            .foregroundColor(hub.hooksReady ? .success : .honey).font(.callout)
                            .help("外部客户端的交互请求需配置对应 Hook。")
                        Spacer()
                        Button("查看智能体接入状态") { hub.open(.usage) }.buttonStyle(Chip(fg: .sky))
                    }.settingRow(height: 48)
                }
            }
            if hub.snapshot.demo {
                Text("接入方式").font(.headline)
                SettingsGroup(hub.theme) {
                    connectionInfo("Codex", "Codex 桌面端", "本机观察会尝试连接共享服务。仅同步到实时问卷时可在这里作答。")
                        .settingRow(first: true)
                    connectionInfo("Antigravity", "Antigravity App", "启用扩展后可回复原会话。问答和命令复核可单独配置。")
                        .settingRow()
                    connectionInfo("ZCode", "ZCode", "可在本机接入问答、审批和本轮补充，按需添加即时回复扩展。")
                        .settingRow()
                }
            } else {
                DesktopSetup(hub: hub)
            }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if section <= 0 { general }
                if section < 0 || section == 1 { StripControls(hub: hub) }
                if section < 0 || section == 2 { NoticePreferences(hub: hub) }
                if section < 0 || section == 3 {
                    if section < 0 {
                        SettingSwitch(title: "显示桌面宠物", isOn: $hub.pet)
                    } else {
                        SettingsGroup(hub.theme) {
                            SettingSwitch(title: "显示桌面宠物", isOn: $hub.pet).settingRow(first: true)
                        }
                    }
                    PetPreferences(hub: hub)
                }
                if section < 0 || section == 4 { connections }
                if section < 0 || section == 5 { AboutAgentHub(hub: hub) }
            }
            .toggleStyle(.switch).frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, section < 0 ? 17 : 22)
            .padding(.top, section < 0 ? 17 : 0).padding(.bottom, 20)
        }
        .scrollContentBackground(.hidden)
    }
}

@MainActor
private struct AboutAgentHub: View {
    @ObservedObject var hub: HubState
    private let shortcuts = [
        ("显示会话", "⌘ 1"), ("查看用量", "⌘ 2"), ("打开设置", "⌘ ,"),
        ("新建会话", "⌘ N"), ("搜索会话列表", "⌘ F"), ("在用量页刷新全部", "⌘ R"),
        ("回到原会话（支持定位时）", "⌘ O"), ("从新建页启动任务", "⌘ ↩"),
        ("发送聊天消息", "↩  /  ⌘ ↩"), ("聊天输入框换行", "⇧ ↩"),
        ("选择答案", "1–8  /  ↑ ↓"), ("提交回答", "↩"), ("退出搜索、返回或收起", "Esc")
    ]

    private func binding(_ index: Int) -> some View {
        let shape = RoundedRectangle(cornerRadius: 5, style: .continuous)
        return HStack {
            Text(shortcuts[index].0)
            Spacer()
            Text(shortcuts[index].1).font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                .foregroundColor(.white.opacity(0.84)).padding(.horizontal, 7).frame(minWidth: 36, minHeight: 21)
                .background(Color.white.opacity(0.08), in: shape)
                .overlay(shape.strokeBorder(Color.white.opacity(0.13)))
        }.settingRow(first: index == 0, height: 32)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SettingsGroup(hub.theme) {
                HStack(spacing: 12) {
                    Image(nsImage: hub.icon).resizable().scaledToFit().frame(width: 40, height: 40)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        Text("AgentHub").font(.system(size: 16, weight: .semibold))
                        Text("macOS · 本机会话与任务助手").font(.system(size: 12)).foregroundColor(.dim)
                    }
                    Spacer()
                    if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                        Text("v" + version).font(.system(size: 11.5, weight: .medium, design: .monospaced))
                            .foregroundColor(.sky).padding(.horizontal, 9).padding(.vertical, 4)
                            .background(Color.actionBlue.opacity(0.14), in: Capsule())
                    }
                }.settingRow(first: true, height: 68)
            }
            Text("AgentHub 窗口获得焦点时可用").font(.headline)
            SettingsGroup(hub.theme) {
                ForEach(shortcuts.indices, id: \.self) { index in binding(index) }
            }
            HStack {
                Spacer()
                Button("退出 AgentHub") { NSApp.terminate(nil) }.buttonStyle(Chip(fg: .coral))
            }
        }
    }
}

@MainActor
private struct StartView: View {
    @ObservedObject var hub: HubState
    @FocusState private var editing: Bool
    @State private var samplePath = ""
    @State private var samples: [String: String] = [:]
    private var path: String { hub.snapshot.demo ? samplePath : hub.folder }

    private var recent: [String] {
        var seen = Set<String>()
        let recent = hub.snapshot.sorted.sorted { $0.updated > $1.updated }
        var result: [String] = []
        for row in recent {
            let directory = row.cwd
            guard directory.hasPrefix("/"), !directory.hasPrefix("//"),
                  !directory.contains("\n"), seen.insert(directory).inserted else { continue }
            result.append(directory)
            if result.count == 4 { break }
        }
        return result
    }

    private func choose(_ directory: String) {
        if hub.snapshot.demo { samplePath = directory; return }
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: directory, isDirectory: &isDirectory),
              isDirectory.boolValue else {
            hub.message = "无法访问此目录，请重新选择。"
            return
        }
        hub.folder = directory
        hub.message = ""
    }

    private func step(_ title: String) -> some View {
        Text(title).font(.system(size: 12, weight: .semibold)).foregroundColor(.dim)
    }

    private func agentButton(_ item: AgentInfo) -> some View {
        let chosen = hub.selectedAgent == item.agent
        let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        return Button { hub.selectedAgent = item.agent } label: {
            HStack(spacing: 7) {
                AgentLogo(agent: item.agent, side: 18)
                Text(item.agent).font(.system(size: 13, weight: .semibold))
                if let quota = item.stripValue {
                    Text(quota).font(.system(size: 11, design: .monospaced))
                        .foregroundColor(readingTint(item.leading))
                }
            }
            .lineLimit(1).minimumScaleFactor(0.8)
            .frame(maxWidth: .infinity, minHeight: 36).contentShape(shape)
            .background(chosen ? Color.actionBlue.opacity(0.14) : Color.card, in: shape)
            .overlay(shape.strokeBorder(chosen ? Color.actionBlue : Color.hairline))
        }
        .buttonStyle(.plain).help(item.summary)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    private var folders: some View {
        let paths = recent
        return VStack(alignment: .leading, spacing: 8) {
            step("2. 工作目录")
            if !paths.isEmpty {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: hub.panelWidth >= 680 ? 4 : 2), spacing: 6) {
                    ForEach(paths, id: \.self) { directory in
                        let selected = path == directory
                        Button { choose(directory) } label: {
                            Text((directory as NSString).abbreviatingWithTildeInPath)
                                .font(.system(size: 11.5, design: .monospaced))
                                .lineLimit(1).truncationMode(.middle)
                                .frame(maxWidth: .infinity).contentShape(Rectangle())
                        }
                        .buttonStyle(Chip(fg: selected ? .sky : .primary,
                                          bg: selected ? Color.actionBlue.opacity(0.14) : Color.card))
                        .help(directory).accessibilityAddTraits(selected ? .isSelected : [])
                    }
                }
            }
            Button { hub.selectFolder() } label: {
                HStack(spacing: 8) {
                    Image(systemName: "folder").foregroundColor(.sky)
                    Text(path.isEmpty ? "选择工作目录…" : path)
                        .lineLimit(1).truncationMode(.middle).help(path)
                    Spacer()
                    if !path.isEmpty { Text("更改").foregroundColor(.sky) }
                    Image(systemName: "chevron.right").font(.system(size: 10)).foregroundColor(.dim)
                }
                .padding(.horizontal, 11).frame(height: 33).contentShape(Rectangle())
                .background(Color.card, in: RoundedRectangle(cornerRadius: 9))
            }.buttonStyle(.plain).disabled(hub.snapshot.demo)
        }
    }

    private func promptField(_ item: AgentInfo) -> some View {
        let demo = hub.snapshot.demo
        let prompt = Binding<String>(
            get: { (demo ? samples[item.agent] : hub.prompts[item.agent]) ?? "" },
            set: { if demo { samples[item.agent] = $0 } else { hub.prompts[item.agent] = $0 } }
        )
        return VStack(alignment: .leading, spacing: 8) {
            step("3. 任务提示词")
            TextEditor(text: prompt)
                .focused($editing).font(.system(size: 14)).scrollContentBackground(.hidden)
                .background(EditorScroller())
                .padding(9).frame(height: 118)
                .background(Color.card, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(editing ? Color.actionBlue : Color.hairline))
                .overlay(alignment: .topLeading) {
                    if prompt.wrappedValue.isEmpty {
                        Text("描述你希望 \(item.agent) 在所选目录中完成的任务…")
                            .foregroundColor(.muted).padding(.horizontal, 14).padding(.vertical, 10)
                            .allowsHitTesting(false)
                    }
                }
                .accessibilityLabel("任务描述").simultaneousGesture(TapGesture().onEnded { hub.activateEditor() })
        }
    }

    private func launchControls(_ item: AgentInfo) -> some View {
        HStack(spacing: 12) {
            if hub.snapshot.demo {
                Text("演示模式不会启动真实任务。").foregroundColor(.honey)
            } else if item.canStart == true {
                Text("使用本机 \(item.agent) 的客户端配置，可能消耗额度。").foregroundColor(.dim)
            } else {
                Button("查看接入状态") {
                    hub.usageAnchor = item.agent
                    hub.open(.usage)
                }.buttonStyle(Chip(fg: .sky))
            }
            Spacer(minLength: 0)
            Button {
                guard hub.selectedAgent == item.agent else { return }
                hub.launch()
            } label: {
                Label("启动新会话  ⌘↩", systemImage: "play.fill")
            }
            .modifier(HubPrimary()).disabled(!hub.canLaunch)
            .keyboardShortcut(.return, modifiers: .command).help("启动新会话 ⌘↩")
        }
        .font(.system(size: 12)).frame(height: 56)
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    VStack(alignment: .leading, spacing: 8) {
                        step("1. 选择智能体")
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: hub.panelWidth >= 680 ? 4 : 2), spacing: 8) {
                            ForEach(hub.snapshot.agents) { item in agentButton(item) }
                        }
                        if let item = hub.selectedProvider {
                            let status = item.canStart == true ? "支持直接新建会话" : "暂时无法新建会话"
                            let hint = item.hint.flatMap { $0.isEmpty ? nil : $0 } ?? item.subtitle
                            Text(hub.snapshot.demo ? item.summary : status + " · " + hint)
                                .font(.system(size: 11.5)).foregroundColor(.muted)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    folders
                    if let item = hub.selectedProvider { promptField(item).id(item.agent) }
                }
                .padding(.vertical, 12).frame(maxWidth: .infinity, alignment: .leading)
            }
            Divider()
            if let item = hub.selectedProvider { launchControls(item) }
        }
    }
}

@MainActor
private struct PanelCommands: View {
    @ObservedObject var hub: HubState
    var body: some View {
        Group {
            Button(hub.pinned ? "取消固定" : "固定悬浮窗") { hub.pin() }
            Button(hub.muted ? "关闭专注模式" : "开启专注模式") { hub.muted.toggle() }
            if hub.snapshot.demo {
                Button("退出演示") { hub.demonstration(false) }
            } else if hub.page != .start {
                Button("新建任务") { hub.open(.start) }.keyboardShortcut("n", modifiers: .command)
            }
            Button("用量与接入") { hub.open(.usage) }
            Button("设置…") { hub.open(.settings) }.keyboardShortcut(",", modifiers: .command)
            Button("收起") { hub.collapse() }
        }
    }
}

@MainActor
struct UnderlineTab: View {
    let title: String
    var count: Int? = nil
    let selected: Bool
    let selection: Namespace.ID
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Text(title).font(.system(size: 13, weight: selected ? .semibold : .regular))
                if let count, count > 0 {
                    Text(String(count)).monospacedDigit().font(.system(size: 11.5, weight: .medium))
                        .foregroundColor(selected ? .sky : .muted)
                }
            }
            .lineLimit(1).minimumScaleFactor(0.83)
            .foregroundColor(selected || hovered ? .primary : .dim)
            .frame(height: 31)
            .overlay(alignment: .bottom) {
                if selected {
                    Capsule().fill(Color.sky).frame(height: 2)
                        .matchedGeometryEffect(id: "underline", in: selection)
                }
            }
            .padding(.horizontal, 8).contentShape(Rectangle())
        }
        .buttonStyle(.plain).onHover { hovered = $0 }
        .accessibilityLabel(Text(count.map { "\(title) \($0)" } ?? title))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

@MainActor
private struct SessionFilters: View {
    @ObservedObject var hub: HubState

    private func tab(_ title: String, value: Int) -> some View {
        let active = hub.filter == value
        return Button {
            guard !active else { return }
            hub.filter = value
            hub.open(.list)
        } label: {
            Text(title)
                .foregroundColor(active ? .white : .dim)
                .padding(.horizontal, 8).frame(height: 22)
                .background(active ? Color.thumb : .clear, in: RoundedRectangle(cornerRadius: 6))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityAddTraits(active ? .isSelected : [])
    }

    var body: some View {
        HStack(spacing: 0) {
            tab("待处理", value: 1)
            tab("活跃", value: 2)
            tab("全部 (\(hub.scopedRows.count))", value: 0)
        }
        .font(.system(size: 11.5, weight: .medium)).monospacedDigit().fixedSize()
        .padding(2).background(Color.card, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.hairline))
        .accessibilityElement(children: .contain).accessibilityLabel("会话筛选")
    }
}

@MainActor
private struct SessionSearch: View {
    @ObservedObject var hub: HubState
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 5) {
            Button {
                hub.searchSessions(true)
                focused = true
            } label: {
                Image(systemName: "magnifyingglass").foregroundColor(.dim)
            }
            .buttonStyle(.plain).keyboardShortcut("f", modifiers: .command)
            .accessibilityLabel("搜索会话").help("搜索会话 ⌘F")
            TextField("搜索会话或工作区…", text: $hub.sessionQuery)
                .textFieldStyle(.plain).focused($focused)
                .onChange(of: focused) { active in
                    if active && !hub.searching { hub.searchSessions(true) }
                }
                .onExitCommand { hub.searchSessions(false) }
            if !hub.sessionQuery.isEmpty {
                Button {
                    hub.sessionQuery = ""
                    focused = true
                } label: { Image(systemName: "xmark.circle.fill").foregroundColor(.dim) }
                .buttonStyle(.plain).accessibilityLabel("清空搜索")
            }
        }
        .font(.system(size: 12)).padding(.horizontal, 8).frame(height: 27)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(focused ? Color.actionBlue : Color.hairline))
        .onChange(of: hub.searching) { focused = $0 }
        .onAppear { if hub.searching { focused = true } }
    }
}

@MainActor
private struct Cards: View {
    @ObservedObject var hub: HubState
    let page: Page

    private var grouping: some View {
        Picker("会话分组", selection: $hub.groupByStatus) {
            Text("按智能体").tag(false)
            Text("状态优先").tag(true)
        }
        .pickerStyle(.segmented).labelsHidden().controlSize(.regular)
        .frame(width: 144).accessibilityLabel("会话分组")
    }

    private var startButton: some View {
        Button { hub.open(.start) } label: {
            HStack(spacing: 4) {
                Image(systemName: "plus").font(.system(size: 10, weight: .semibold))
                Text("新任务")
            }
        }
        .buttonStyle(Chip(fg: .white, bg: .actionBlue)).fixedSize()
        .keyboardShortcut("n", modifiers: .command).help("新任务 ⌘N")
    }

    private var collapseButton: some View {
        Button { hub.collapse() } label: {
            HStack(spacing: 5) {
                Text("收起")
                Text("ESC").font(.system(size: 9, weight: .medium, design: .monospaced))
                    .foregroundColor(.dim).padding(.horizontal, 3).padding(.vertical, 1)
                    .background(Color.thumb, in: RoundedRectangle(cornerRadius: 4))
            }
        }.buttonStyle(Chip()).fixedSize().help("收起悬浮窗")
    }

    private var listHeader: some View {
        let wide = hub.panelWidth >= 780
        return VStack(spacing: 8) {
            HStack(spacing: wide ? 9 : 6) {
                if wide || hub.panelWidth >= 510 {
                    Text("会话列表").font(.system(size: 14.5, weight: .semibold)).fixedSize()
                }
                SessionFilters(hub: hub)
                if wide { grouping }
                Spacer(minLength: 0)
                if wide { SessionSearch(hub: hub).frame(minWidth: 118, maxWidth: 180) }
                startButton
                collapseButton
            }
            if !wide {
                HStack(spacing: 9) {
                    grouping
                    SessionSearch(hub: hub)
                }
            }
        }
        .frame(height: wide ? 52 : 85)
    }

    private var header: some View {
        Group {
            if page == .list {
                listHeader
            } else {
                HStack(spacing: 10) {
                    Button { hub.open(.list) } label: {
                        Label("会话列表", systemImage: "arrow.left")
                    }.buttonStyle(Chip()).fixedSize()
                    Text(page == .start ? "启动新任务" : page.title)
                        .font(.system(size: 14.5, weight: .semibold))
                    if page == .start && hub.panelWidth >= 650 {
                        Text("选择智能体和工作目录，创建独立会话")
                            .font(.system(size: 11.5)).foregroundColor(.muted)
                    }
                    Spacer(minLength: 6)
                    collapseButton
                }
                .frame(height: 52)
            }
        }
        .background {
            if hub.placement == .floating {
                DragSurface(click: {}, moved: { hub.moveHUD(false) })
            }
        }
    }

    @ViewBuilder private var bodyPage: some View {
        switch page {
        case .list: SessionList(hub: hub).id("\(hub.scope ?? "*")-\(hub.filter)-\(hub.groupByStatus)")
        case .interaction:
            VStack(spacing: 16) {
                Text("此请求已结束或已更新。").foregroundColor(.dim)
                if !hub.snapshot.requests.isEmpty {
                    Button("查看下一条待办") { hub.focusPending() }.buttonStyle(Chip(fg: .sky))
                }
            }
        case .detail(let key):
            Detail(hub: hub, key: key).id(hub.snapshot.find(key)?.panelIdentity ?? key)
        case .start: StartView(hub: hub)
        case .usage: UsageView(hub: hub)
        case .settings: Preferences(hub: hub)
        }
    }

    private var footer: some View {
        HStack(spacing: 12) {
            Button { hub.open(.settings) } label: {
                Label("设置", systemImage: "gearshape")
                    .frame(height: 29).contentShape(Rectangle())
            }
            .keyboardShortcut(",", modifiers: .command).help("设置 ⌘,")
            Button { hub.openPetSettings() } label: {
                Label("桌面宠物", systemImage: "pawprint")
            }.help("桌面宠物与图库")
            Menu {
                PanelCommands(hub: hub)
            } label: {
                Image(systemName: "ellipsis").font(.system(size: 14, weight: .semibold))
                    .frame(width: 24, height: 26).contentShape(Rectangle())
            }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
            .accessibilityLabel("更多操作").help("更多操作")
            if page == .list, let agent = hub.scope {
                Button { hub.openAllSessions() } label: {
                    Label(agent, systemImage: "xmark.circle.fill").lineLimit(1)
                }.help("清除智能体筛选")
            }
            Spacer(minLength: 0)
            if let title = hub.snapshot.refreshTitle {
                Text(title).lineLimit(1).truncationMode(.middle)
            }
            Button {
                if hub.page == .list { hub.usageAnchor = hub.scope }
                hub.open(hub.page == .usage ? .list : .usage)
            } label: {
                Label(page == .usage ? "返回会话" : "用量",
                      systemImage: page == .usage ? "list.bullet" : "chart.bar")
                    .frame(height: 29).contentShape(Rectangle())
            }.help(page == .usage ? "返回会话" : "用量与接入")
        }
        .buttonStyle(.plain).font(.system(size: 12, weight: .medium)).foregroundColor(.dim)
        .padding(.horizontal, 4).padding(.bottom, 4).frame(height: 35)
    }

    private var displayFooter: Bool {
        if case .detail = page { return false }
        return true
    }
    private var message: String {
        if !hub.message.isEmpty { return hub.message }
        if hub.snapshot.demo { return "" }
        if case .detail(let key) = page, let row = hub.snapshot.find(key),
           row.relay == "delivered" || row.guidance == hub.snapshot.notice { return "" }
        return hub.snapshot.notice
    }
    var body: some View {
        let notice = message
        return VStack(spacing: 0) {
            if displayFooter {
                // Clean negative space between header and content: zero top header divider line.
                header
            }
            if !notice.isEmpty {
                HStack {
                    Text(notice).font(.system(size: 12)).foregroundColor(.honey)
                        .lineLimit(2).help(notice).textSelection(.enabled)
                    Spacer()
                    if !hub.message.isEmpty {
                        Tool(system: "xmark", text: "关闭提示") { hub.message = "" }
                    }
                }.padding(.horizontal, 9).padding(.vertical, 6)
            }
            bodyPage.frame(maxWidth: .infinity, maxHeight: .infinity)
            if displayFooter && page != .start {
                footer
            }
        }
        .padding(.horizontal, hub.panelWidth >= 600 ? 20 : 13)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(displayFooter ? Color.clear : Color(rgb: 0x18181A))
    }
}

private struct HUDHitRegion: Shape {
    let layout: HUDLayout?
    let expanded: Bool
    func path(in rect: CGRect) -> Path {
        guard let layout else { return Path(rect) }
        return layout.hitPath(expanded: expanded)
    }
}

@MainActor
struct HUD: View {
    @AppStorage("advancedMotion") private var advancedMotion = true
    @AppStorage("stripAlpha") private var stripAlpha = 1.0
    @AppStorage("cardAlpha") private var cardAlpha = 1.0
    @ObservedObject var hub: HubState

    @ObservedObject var motion: PanelMotion

    init(hub: HubState, motion: PanelMotion? = nil) {
        self.hub = hub
        self.motion = motion ?? PanelMotion(expanded: hub.expanded)
    }

    @ViewBuilder private var attached: some View {
        if hub.expanded || motion.moving {
            let page = motion.closingPage ?? hub.page
            Group {
                if case .interaction(let key) = page, let row = hub.snapshot.find(key), row.interactive {
                    InteractionCard(hub: hub, row: row).id(key)
                } else {
                    Cards(hub: hub, page: page)
                }
            }
            .modifier(PanelPresentation(travel: motion.travel, placement: hub.placement,
                                        size: motion.layout?.card?.size ?? CGSize(width: hub.panelWidth, height: hub.cardHeight),
                                        glide: motion.glide, notch: motion.layout?.notchOrigin,
                                        theme: hub.theme, rimController: hub.rimController))
            .environment(\.materialAlpha, cardAlpha)
            .transition(.identity)
            .allowsHitTesting(hub.expanded && !motion.moving)
            .accessibilityHidden(!hub.expanded || motion.moving)
        } else if let item = hub.preview {
            let row = hub.hoveredSession.flatMap { hub.snapshot.find($0) }
            Peek(item: item, theme: hub.theme, row: row, state: row.map { hub.visualState(for: $0) } ?? .idle)
        }
    }

    private var bar: some View {
        Bar(hub: hub, vertical: hub.placement.vertical)
            .environment(\.materialAlpha, hub.topBand != nil ? 1 : stripAlpha)
            .onHover { if !hub.expanded && !motion.holdingFrame { hub.hover($0) } }
    }

    @ViewBuilder private var surface: some View {
        if let layout = motion.layout {
            let strip = layout.local(layout.bar)
            // Pin each child to an already aligned screen origin. Centering
            // inside an odd-width parent would introduce a second rounding.
            ZStack(alignment: .topLeading) {
                if !layout.joinedNotch && (!hub.expanded || motion.moving) {
                    bar.frame(width: strip.width, height: strip.height)
                        .offset(x: strip.minX, y: strip.minY)
                        .allowsHitTesting(!hub.expanded)
                }
                if let popup = layout.card {
                    let card = layout.local(popup)
                    attached.frame(width: card.width, height: card.height)
                        .offset(x: card.minX, y: card.minY)
                    if layout.joinedNotch, hub.expanded, !motion.moving, motion.glide == nil,
                       let band = hub.topBand, band.gap > 4 {
                        ExpandedBand(hub: hub, band: band, popup: popup)
                            .offset(x: card.minX, y: card.minY)
                    }
                }
                // Only the compact icons dissolve across the first third of
                // travel. The single underlying shell owns the fill and rim.
                if layout.joinedNotch, motion.moving, let band = hub.topBand {
                    TimelineView(.animation) { _ in
                        let now = ProcessInfo.processInfo.systemUptime
                        let amount = motion.travel.position(at: now, layer: .content)
                        NotchStrip(hub: hub, band: band)
                            .opacity(min(1, max(0, 1 - Double(amount) * (motion.revealed ? 3 : 2.2))))
                    }
                    .frame(width: strip.width, height: strip.height)
                    .offset(x: strip.minX, y: strip.minY)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
            .frame(width: layout.frame.width, height: layout.frame.height, alignment: .topLeading)
        } else if hub.expanded {
            attached
        } else if hub.placement.vertical {
            HStack(spacing: 6) {
                if hub.placement == .right { attached }
                bar
                if hub.placement == .left { attached }
            }
        } else if hub.placement == .bottom {
            VStack(spacing: 4) {
                attached
                bar
            }
        } else {
            VStack(spacing: 4) {
                bar
                attached
            }
        }
    }

    var body: some View {
        surface
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: motion.layout != nil ? .topLeading : .top)
        .environment(\.hubButton, hub.theme.send)
        .font(.system(size: 13)).foregroundColor(hub.theme.ink)
        .environment(\.colorScheme, .dark)
        .contentShape(HUDHitRegion(layout: motion.layout, expanded: hub.expanded))
        .onHover { if hub.expanded { hub.hover($0) } }
        .onChange(of: advancedMotion) { _ in hub.layout() }
        .onExitCommand {
            guard hub.expanded else { return }
            switch hub.page {
            case .list where hub.searching: hub.searchSessions(false)
            case .list, .interaction: hub.collapse()
            default: hub.open(.list)
            }
        }
    }
}
