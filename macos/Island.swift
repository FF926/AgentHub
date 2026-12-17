import SwiftUI

extension IslandActivity {
    static func accent(_ agent: String) -> Color {
        switch agent {
        case "Codex": return Color(rgb: 0x65dfc6)
        case "Claude Code", "Claude": return Color(rgb: 0xff996f)
        case "Antigravity": return Color(rgb: 0xb2a0ff)
        case "ZCode": return Color(rgb: 0x70b5ff)
        default: return Color(rgb: 0x9fc9ff)
        }
    }
    var accent: Color { Self.accent(agent) }
}

extension IslandActivity.Phase {
    var tint: Color {
        switch self {
        case .running: return .running
        case .question: return .sky
        case .approval: return .honey
        case .done: return Color(rgb: 0x8cf18e)
        }
    }

    var symbol: String {
        switch self {
        case .running: return "waveform"
        case .question: return "questionmark"
        case .approval: return "checkmark.shield.fill"
        case .done: return "checkmark"
        }
    }
}

/// SwiftUI draws the chip in the existing HUD surface. The progress arc
/// follows measured work only, with no polling or perpetual animation.
@MainActor
struct IslandChip: View {
    @ObservedObject var hub: HubState
    let activity: IslandActivity
    let vertical: Bool
    @State private var highlighted = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var tint: Color { activity.accent }
    private var caption: String {
        guard !vertical, activity.phase == .running,
              let row = hub.snapshot.find(activity.key), !row.updatePreview.isEmpty else { return activity.agent }
        return row.updatePreview
    }
    private var narrow: Bool { vertical && !hub.snapshot.options.showUsage }
    private var width: CGFloat {
        if vertical { return narrow ? 33 : 94 }
        return StripMetrics.islandWidth
    }
    private var hint: String {
        let step = activity.fraction.map { " · " + $0 } ?? ""
        return activity.agent + " · " + activity.phase.label + step
    }
    private var symbol: some View {
        ZStack {
            Circle().fill(tint.opacity(highlighted ? 0.27 : 0.16))
            if let progress = activity.progress {
                Circle().strokeBorder(tint.opacity(0.18), lineWidth: 1.5)
                Circle().trim(from: 0, to: CGFloat(progress))
                    .stroke(tint, style: StrokeStyle(lineWidth: 1.7, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            AgentLogo(agent: activity.agent, side: 18)
        }
        .frame(width: 26, height: 26)
    }

    var body: some View {
        let active = !reduceMotion && !hub.muted && MotionPolicy.current(hub.snapshot.pet) == .normal
        return HStack(spacing: vertical ? 5 : 7) {
            symbol
            if !narrow {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 3) {
                        Text(activity.phase.label).font(.system(size: 12, weight: .semibold))
                        if let fraction = activity.fraction, !vertical {
                            Text(fraction).font(.system(size: 10, weight: .medium)).monospacedDigit()
                        }
                    }
                    .foregroundColor(activity.phase.tint)
                    Text(caption).font(.system(size: 10, weight: .medium))
                        .foregroundColor(.white.opacity(0.85))
                }
                .lineLimit(1).minimumScaleFactor(0.74)
                Spacer(minLength: 0)
            }
        }
        .padding(.leading, narrow ? 0 : 4).padding(.trailing, narrow ? 0 : 5)
        .frame(width: width, height: 33)
        .background(Capsule().fill(LinearGradient(
            colors: [tint.opacity(highlighted ? 0.23 : 0.13), tint.opacity(highlighted ? 0.12 : 0.035)],
            startPoint: .leading, endPoint: .trailing)))
        .overlay(Capsule().strokeBorder(tint.opacity(highlighted ? 0.38 : 0.13), lineWidth: 0.75))
        .overlay(alignment: .bottom) {
            if let progress = activity.progress, !vertical {
                Capsule().fill(tint.opacity(0.22))
                    .overlay(alignment: .leading) {
                        Capsule().fill(tint).frame(width: (width - 48) * CGFloat(progress))
                    }
                    .frame(width: width - 48, height: 2).offset(x: 10, y: -1)
            }
        }
        .animation(active ? .easeInOut(duration: 0.32) : nil, value: activity.agent)
        .animation(active ? .easeOut(duration: 0.16) : nil, value: activity.progress)
        .animation(active ? .easeOut(duration: 0.12) : nil, value: highlighted)
        .overlay(DragSurface(click: { hub.openIsland(activity) }, moved: { hub.moveHUD(false) }))
        .onHover { highlighted = $0 }
        .help(hint + "，点击查看会话，拖动移动悬浮窗")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(hint))
        .accessibilityHint("查看对应会话")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { hub.openIsland(activity) }
    }
}
