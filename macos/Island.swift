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
    var visualState: AgentVisualState {
        switch self {
        case .running: return .running
        case .question: return .question
        case .approval: return .pending
        case .done: return .done
        }
    }

    var tint: Color { visualState.palette.color }

    var symbol: String {
        switch self {
        case .running: return "waveform"
        case .question: return "questionmark"
        case .approval: return "checkmark.shield.fill"
        case .done: return "checkmark"
        }
    }
}

/// Minimalist live activity chip: zero inner backing circle, flat `butt`-cap progress arc,
/// zero resting shell border, and zero drop shadow.
@MainActor
struct IslandChip: View {
    @ObservedObject var hub: HubState
    let activity: IslandActivity
    let vertical: Bool
    @State private var highlighted = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var tint: Color { hub.activityState(activity).palette.color }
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
        return activity.agent + " · " + hub.activityState(activity).palette.label + step
    }
    private var symbol: some View {
        ZStack {
            // Minimalist icon slot: no inner circle or square backing plate.
            if let progress = activity.progress {
                Circle().stroke(Color.white.opacity(0.08), lineWidth: 1.7)
                Circle().trim(from: 0, to: CGFloat(progress))
                    .stroke(tint, style: StrokeStyle(lineWidth: 1.95, lineCap: .butt))
                    .rotationEffect(.degrees(-90))
            }
            AgentLogo(agent: activity.agent, side: 18)
        }
        .frame(width: 26, height: 26)
    }

    var body: some View {
        let active = !reduceMotion && hub.allowsRim
        return HStack(spacing: vertical ? 5 : 7) {
            symbol
            if !narrow {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 3) {
                        Text(hub.activityState(activity).palette.label).font(.system(size: 12, weight: .semibold))
                        if let fraction = activity.fraction, !vertical {
                            Text(fraction).font(.system(size: 10, weight: .medium)).monospacedDigit()
                        }
                    }
                    .foregroundColor(tint)
                    Text(caption).font(.system(size: 10, weight: .medium))
                        .foregroundColor(Color(rgb: 0xF5F7FA).opacity(0.85))
                }
                .lineLimit(1).minimumScaleFactor(0.74)
                Spacer(minLength: 0)
            }
        }
        .padding(.leading, narrow ? 0 : 4).padding(.trailing, narrow ? 0 : 5)
        .frame(width: width, height: 33)
        .background(Capsule().fill(tint.opacity(highlighted ? 0.16 : 0.08)))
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
