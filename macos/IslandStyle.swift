import SwiftUI

/// Shared material for the strip, the inbox, compact notices and decisions.
struct HubSurface: View {
    let material: Int
    var accent: Color? = nil
    @Environment(\.accessibilityReduceTransparency) private var opaque

    static func strip(_ material: Int) -> Color {
        switch material {
        case 1: return Color(rgb: 0x242c36)
        case 2: return Color(rgb: 0x151932)
        default: return .shell
        }
    }

    private var colors: [Color] {
        switch material {
        case 1: return [Color(rgb: 0x303947), Color(rgb: 0x161d27)]
        case 2: return [Color(rgb: 0x222948), Color(rgb: 0x101527)]
        default: return [Color(rgb: 0x242426), .shell]
        }
    }

    var body: some View {
        let glass = material == 1 && !opaque
        ZStack {
            if glass { Rectangle().fill(.ultraThinMaterial) }
            LinearGradient(colors: colors, startPoint: .topLeading, endPoint: .bottomTrailing)
                .opacity(glass ? 0.82 : 1)
            if let accent {
                RadialGradient(colors: [accent.opacity(0.13), .clear], center: .topLeading, startRadius: 0, endRadius: 355)
            }
        }
    }
}

extension IslandActivity.Phase {
    func breathRadius(when: Int, size: Int) -> CGFloat? {
        switch self {
        case .approval, .question: guard when == 1 || when == 3 else { return nil }
        case .running: guard when == 2 || when == 3 else { return nil }
        case .done: return nil
        }
        let radii: [CGFloat] = [4, 8, 13]
        return radii[min(2, max(0, size))]
    }
}

/// Animate only the clipped edge. Nothing changes the screen safe area,
/// hit targets, window bounds or progress readout.
@MainActor
struct IslandRim<S: Shape>: View {
    @ObservedObject var hub: HubState
    let shape: S
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @AppStorage("rimPower") private var power = 1.0
    @AppStorage("rimPeriod") private var period = 2.8
    private func edge(_ tint: Color, _ radius: CGFloat) -> some View {
        TimelineView(.animation(minimumInterval: 1.0 / 24)) { _ in
            let t = ProcessInfo.processInfo.systemUptime.truncatingRemainder(dividingBy: period)
            let level = 0.5 - 0.5 * cos(2 * Double.pi * t / period)
            let spread = radius * CGFloat(0.52 + 0.48 * level)
            ZStack {
                shape.stroke(tint.opacity(0.22 + 0.53 * level), lineWidth: spread)
                    .blur(radius: spread * 0.42)
                shape.stroke(tint.opacity(0.16 + 0.46 * level), lineWidth: 2)
                shape.stroke(RadialGradient(colors: [Color.white.opacity(0.51), tint.opacity(0)],
                                            center: UnitPoint(x: CGFloat(0.15 + level * 0.7), y: 1),
                                            startRadius: 0, endRadius: 78), lineWidth: 2)
            }
            .clipShape(shape)
            .overlay(shape.stroke(tint.opacity(min(1, power * (0.12 + level * 0.48))), lineWidth: 2)
                .blur(radius: spread * 0.25))
            .opacity(min(1, power))
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    var body: some View {
        if power > 0, !hub.expanded, !hub.muted, !hub.panelAsleep, !reduceMotion, hub.rimMotionAllowed,
           let activity = hub.strip.activity,
           let radius = activity.phase.breathRadius(when: hub.option("breath_when"), size: hub.option("breath_size")) {
            edge(activity.accent, radius)
        }
    }
}
