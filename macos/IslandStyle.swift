import AppKit
import SwiftUI

// MARK: - 1. Pure Black OLED Single Theme (Legacy 4-Theme Switcher Removed)

/// Single unified Pure Black OLED + Pure Flat Zero-Shadow aesthetic
/// ported directly from `agenthub_motion_system.html`.
enum HubTheme: Int, CaseIterable, Identifiable {
    case oled = 0

    var id: Int { rawValue }
    static let storageKey = "appearanceThemeV1"
    static func saved(in defaults: UserDefaults = .standard) -> HubTheme { .oled }

    var name: String { "纯黑 OLED" }
    var scheme: ColorScheme { .dark }
    var buttonInk: Color { Color(rgb: 0x050507) }
    var customBase: Color? { nil }
    var backdrop: Color { Color(rgb: 0x050507) }
    var base: Color { Color(rgb: 0x000000) }
    var cardSurface: Color { Color(rgb: 0x0A0A0E) }
    var inputSurface: Color { Color(rgb: 0x0F1016) }
    var send: Color { Color(rgb: 0xFFFFFF) }
    var ink: Color { Color(rgb: 0xF5F7FA) }
    var secondaryInk: Color { Color(rgb: 0x9AA3B5) }
    var tertiaryInk: Color { Color(rgb: 0x646D80) }
    var controlTint: Color { Color(rgb: 0x38BDF8) }
    var settingsFill: Color { Color(rgb: 0x0A0A0E) }
    var detailWidth: CGFloat { 478 }

    func detailHeight(width: CGFloat, session: Session) -> CGFloat {
        let concise = session.history?.count == 1 &&
            (session.history?.first?.text.utf8.count ?? 1024) <= 500 && !session.pending
        if concise {
            let rows = session.history?.first?.md?.tables?.reduce(0) { $0 + $1.count } ?? 0
            let tableRoom = min(80, CGFloat(rows) * 16)
            return 360 + tableRoom
        }
        return 450
    }
}

// MARK: - 2. Single Color Truth (`STATE_PALETTE`) & Monotonic Zero-Tail-Flash Envelope

enum AgentVisualState: String, CaseIterable, Equatable, Hashable {
    case idle
    case thinking
    case running
    case pending
    case highRisk = "high-risk"
    case dialogue
    case done
    case error
    case stardust

    struct PaletteSpec: Equatable {
        let label: String
        let aura: (Double, Double, Double)
        let glow: (Double, Double, Double)
        let core: (Double, Double, Double)
        let hex: UInt32
        let sd: [UInt32]

        static func == (lhs: PaletteSpec, rhs: PaletteSpec) -> Bool {
            lhs.hex == rhs.hex && lhs.label == rhs.label
        }

        var color: Color { Color(rgb: hex) }
    }

    var palette: PaletteSpec {
        switch self {
        case .thinking:
            return PaletteSpec(label: "思考中", aura: (110, 139, 255), glow: (56, 189, 248),
                               core: (224, 242, 254), hex: 0x6E8BFF,
                               sd: [0x6E8BFF, 0x38BDF8, 0xE0F2FE, 0xFFFFFF])
        case .running:
            return PaletteSpec(label: "执行中", aura: (14, 165, 233), glow: (56, 189, 248),
                               core: (240, 249, 255), hex: 0x38BDF8,
                               sd: [0x0EA5E9, 0x38BDF8, 0xF0F9FF, 0xFFFFFF])
        case .pending:
            return PaletteSpec(label: "待审批", aura: (217, 119, 6), glow: (245, 158, 11),
                               core: (254, 243, 199), hex: 0xF59E0B,
                               sd: [0xD97706, 0xF59E0B, 0xFEF3C7, 0xFFFFFF])
        case .highRisk:
            return PaletteSpec(label: "高危审批", aura: (220, 38, 38), glow: (239, 68, 68),
                               core: (255, 228, 230), hex: 0xEF4444,
                               sd: [0xDC2626, 0xEF4444, 0xFFE4E6, 0xFFFFFF])
        case .dialogue:
            return PaletteSpec(label: "对话中", aura: (124, 58, 237), glow: (167, 139, 250),
                               core: (245, 243, 255), hex: 0xA78BFA,
                               sd: [0x7C3AED, 0xA78BFA, 0xF5F3FF, 0xFFFFFF])
        case .done:
            return PaletteSpec(label: "已完成", aura: (5, 150, 105), glow: (16, 185, 129),
                               core: (236, 253, 245), hex: 0x10B981,
                               sd: [0x059669, 0x10B981, 0xECFDF5, 0xFFFFFF])
        case .error:
            return PaletteSpec(label: "异常错误", aura: (225, 29, 72), glow: (248, 113, 113),
                               core: (255, 228, 230), hex: 0xF87171,
                               sd: [0xE11D48, 0xF87171, 0xFFE4E6, 0xFFFFFF])
        case .stardust:
            return PaletteSpec(label: "星尘灵光", aura: (196, 181, 253), glow: (253, 230, 138),
                               core: (255, 255, 255), hex: 0xFDE68A,
                               sd: [0xC4B5FD, 0xFDE68A, 0xFFFFFF, 0xE0F2FE])
        case .idle:
            return PaletteSpec(label: "空闲静默", aura: (100, 116, 139), glow: (148, 163, 184),
                               core: (226, 232, 240), hex: 0x64748B, sd: [])
        }
    }

    var priority: Int {
        switch self {
        case .highRisk: return 8
        case .pending: return 7
        case .dialogue: return 6
        case .thinking: return 5
        case .running: return 4
        case .error: return 3
        case .done: return 2
        case .stardust: return 1
        case .idle: return 0
        }
    }

    /// `idle` and `error` strictly stop all animation loops (zero CPU/GPU wakeups).
    var isActive: Bool { self != .idle && self != .error }

    static func from(session: Session) -> AgentVisualState {
        switch session.status {
        case "approval":
            let urgent = (session.deadlineMs ?? 0) > 0
            return urgent ? .highRisk : .pending
        case "question":
            return .dialogue
        case "running":
            return .running
        case "done":
            return .done
        case "error":
            return .error
        default:
            return .idle
        }
    }
}

enum RimFlowMode: Equatable {
    case idle, expand, collapse
}

@inline(__always)
func smoothstep(_ e0: Double, _ e1: Double, _ x: Double) -> Double {
    let t = min(1, max(0, (x - e0) / max(1e-5, e1 - e0)))
    return t * t * (3 - 2 * t)
}

/// Exact monotonic envelope from `agenthub_motion_system.html`:
/// strictly `0.000` for `p >= 0.94`, `alpha < 0.002`, `idle` state, or `idle` mode.
func rimEnvelope(p: Double, rimMult: Double = 1.35, state: AgentVisualState, mode: RimFlowMode) -> Double {
    guard state != .idle, mode != .idle, rimMult > 0.01, p < 0.94 else { return 0 }
    let cp = min(1, max(0, p))
    let headFade = smoothstep(0.0, 0.14, cp)
    let tailFade = 1.0 - smoothstep(0.74, 0.94, cp)
    let alpha = headFade * tailFade * rimMult
    return alpha < 0.002 ? 0 : alpha
}

// MARK: - 3. Exact de Casteljau 6-Form Fluid Shell Geometry

enum ShellForm: Equatable {
    case notch, topFloat, freeFloat, left, right, bottom

    var hasEars: Bool {
        switch self {
        case .notch, .bottom, .left, .right: return true
        case .topFloat, .freeFloat: return false
        }
    }

    var isVertical: Bool { self == .left || self == .right }

    static func from(placement: Placement, hasNotch: Bool) -> ShellForm {
        switch placement {
        case .top: return hasNotch ? .notch : .topFloat
        case .floating: return .freeFloat
        case .left: return .left
        case .right: return .right
        case .bottom: return .bottom
        }
    }
}

struct QuadSplit: Equatable {
    let m0: CGPoint
    let m1: CGPoint
    let mid: CGPoint
}

/// Exact de Casteljau quadratic Bezier midpoint split (`t = 0.5`).
func splitQuadMid(_ p0: CGPoint, _ cp: CGPoint, _ p1: CGPoint) -> QuadSplit {
    let m0 = CGPoint(x: (p0.x + cp.x) * 0.5, y: (p0.y + cp.y) * 0.5)
    let m1 = CGPoint(x: (cp.x + p1.x) * 0.5, y: (cp.y + p1.y) * 0.5)
    let mid = CGPoint(x: (m0.x + m1.x) * 0.5, y: (m0.y + m1.y) * 0.5)
    return QuadSplit(m0: m0, m1: m1, mid: mid)
}

/// Unified watertight shell contour for all 6 forms with concave cubic ears (`0.38`)
/// and velocity-gated quadratic meniscus bow, shared identically by fill, clipShape, and SilkRim.
struct FluidShellShape: Shape {
    var form: ShellForm
    var earR: CGFloat = 0
    var cornerR: CGFloat = 24
    var meniscusBow: CGFloat = 0

    var animatableData: AnimatablePair<CGFloat, AnimatablePair<CGFloat, CGFloat>> {
        get { AnimatablePair(earR, AnimatablePair(cornerR, meniscusBow)) }
        set {
            earR = newValue.first
            cornerR = newValue.second.first
            meniscusBow = newValue.second.second
        }
    }

    func path(in rect: CGRect) -> Path {
        guard rect.width > 0, rect.height > 0 else { return Path() }
        let x0 = rect.minX, y0 = rect.minY, x1 = rect.maxX, y1 = rect.maxY
        let cx = rect.midX, cy = rect.midY
        let rr = min(cornerR, rect.width * 0.5, rect.height * 0.5)
        let e = form.hasEars ? max(0, earR) : 0
        let bow = meniscusBow
        var p = Path()

        switch form {
        case .notch:
            let bx0 = x0 + rr, bx1 = x1 - rr
            p.move(to: CGPoint(x: x0 - e, y: y0))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x0, y: y0 + e),
                           control1: CGPoint(x: x0 - e * 0.38, y: y0),
                           control2: CGPoint(x: x0, y: y0 + e * 0.38))
            }
            p.addLine(to: CGPoint(x: x0, y: y1 - rr))
            p.addQuadCurve(to: CGPoint(x: bx0, y: y1), control: CGPoint(x: x0, y: y1))
            p.addQuadCurve(to: CGPoint(x: bx1, y: y1), control: CGPoint(x: cx, y: y1 + bow))
            p.addQuadCurve(to: CGPoint(x: x1, y: y1 - rr), control: CGPoint(x: x1, y: y1))
            p.addLine(to: CGPoint(x: x1, y: y0 + e))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x1 + e, y: y0),
                           control1: CGPoint(x: x1, y: y0 + e * 0.38),
                           control2: CGPoint(x: x1 + e * 0.38, y: y0))
            }
            p.closeSubpath()

        case .bottom:
            let tx0 = x0 + rr, tx1 = x1 - rr
            p.move(to: CGPoint(x: x0 - e, y: y1))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x0, y: y1 - e),
                           control1: CGPoint(x: x0 - e * 0.38, y: y1),
                           control2: CGPoint(x: x0, y: y1 - e * 0.38))
            }
            p.addLine(to: CGPoint(x: x0, y: y0 + rr))
            p.addQuadCurve(to: CGPoint(x: tx0, y: y0), control: CGPoint(x: x0, y: y0))
            p.addQuadCurve(to: CGPoint(x: tx1, y: y0), control: CGPoint(x: cx, y: y0 - bow))
            p.addQuadCurve(to: CGPoint(x: x1, y: y0 + rr), control: CGPoint(x: x1, y: y0))
            p.addLine(to: CGPoint(x: x1, y: y1 - e))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x1 + e, y: y1),
                           control1: CGPoint(x: x1, y: y1 - e * 0.38),
                           control2: CGPoint(x: x1 + e * 0.38, y: y1))
            }
            p.closeSubpath()

        case .left:
            let ry0 = y0 + rr, ry1 = y1 - rr
            p.move(to: CGPoint(x: x0, y: y0 - e))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x0 + e, y: y0),
                           control1: CGPoint(x: x0, y: y0 - e * 0.38),
                           control2: CGPoint(x: x0 + e * 0.38, y: y0))
            }
            p.addLine(to: CGPoint(x: x1 - rr, y: y0))
            p.addQuadCurve(to: CGPoint(x: x1, y: ry0), control: CGPoint(x: x1, y: y0))
            p.addQuadCurve(to: CGPoint(x: x1, y: ry1), control: CGPoint(x: x1 + bow, y: cy))
            p.addQuadCurve(to: CGPoint(x: x1 - rr, y: y1), control: CGPoint(x: x1, y: y1))
            p.addLine(to: CGPoint(x: x0 + e, y: y1))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x0, y: y1 + e),
                           control1: CGPoint(x: x0 + e * 0.38, y: y1),
                           control2: CGPoint(x: x0, y: y1 + e * 0.38))
            }
            p.closeSubpath()

        case .right:
            let ly0 = y0 + rr, ly1 = y1 - rr
            p.move(to: CGPoint(x: x1, y: y0 - e))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x1 - e, y: y0),
                           control1: CGPoint(x: x1, y: y0 - e * 0.38),
                           control2: CGPoint(x: x1 - e * 0.38, y: y0))
            }
            p.addLine(to: CGPoint(x: x0 + rr, y: y0))
            p.addQuadCurve(to: CGPoint(x: x0, y: ly0), control: CGPoint(x: x0, y: y0))
            p.addQuadCurve(to: CGPoint(x: x0, y: ly1), control: CGPoint(x: x0 - bow, y: cy))
            p.addQuadCurve(to: CGPoint(x: x0 + rr, y: y1), control: CGPoint(x: x0, y: y1))
            p.addLine(to: CGPoint(x: x1 - e, y: y1))
            if e > 0 {
                p.addCurve(to: CGPoint(x: x1, y: y1 + e),
                           control1: CGPoint(x: x1 - e * 0.38, y: y1),
                           control2: CGPoint(x: x1, y: y1 + e * 0.38))
            }
            p.closeSubpath()

        case .topFloat, .freeFloat:
            let bx0 = x0 + rr, bx1 = x1 - rr
            p.move(to: CGPoint(x: bx0, y: y0))
            p.addLine(to: CGPoint(x: bx1, y: y0))
            p.addQuadCurve(to: CGPoint(x: x1, y: y0 + rr), control: CGPoint(x: x1, y: y0))
            p.addLine(to: CGPoint(x: x1, y: y1 - rr))
            p.addQuadCurve(to: CGPoint(x: bx1, y: y1), control: CGPoint(x: x1, y: y1))
            p.addQuadCurve(to: CGPoint(x: bx0, y: y1), control: CGPoint(x: cx, y: y1 + bow))
            p.addQuadCurve(to: CGPoint(x: x0, y: y1 - rr), control: CGPoint(x: x0, y: y1))
            p.addLine(to: CGPoint(x: x0, y: y0 + rr))
            p.addQuadCurve(to: CGPoint(x: bx0, y: y0), control: CGPoint(x: x0, y: y0))
            p.closeSubpath()
        }
        return p
    }

    /// Exact symmetric de Casteljau half-paths (`rimA`, `rimB`) meeting at `sp.mid` with 0.00px contour error.
    func rimHalfPaths(in rect: CGRect) -> (Path, Path) {
        guard rect.width > 0, rect.height > 0 else { return (Path(), Path()) }
        let x0 = rect.minX, y0 = rect.minY, x1 = rect.maxX, y1 = rect.maxY
        let cx = rect.midX, cy = rect.midY
        let rr = min(cornerR, rect.width * 0.5, rect.height * 0.5)
        let e = form.hasEars ? max(0, earR) : 0
        let bow = meniscusBow
        var a = Path(), b = Path()

        switch form {
        case .notch:
            let bx0 = x0 + rr, bx1 = x1 - rr
            let sp = splitQuadMid(CGPoint(x: bx0, y: y1), CGPoint(x: cx, y: y1 + bow), CGPoint(x: bx1, y: y1))
            a.move(to: CGPoint(x: cx, y: y0))
            a.addLine(to: CGPoint(x: x0 - e, y: y0))
            if e > 0 { a.addCurve(to: CGPoint(x: x0, y: y0 + e), control1: CGPoint(x: x0 - e * 0.38, y: y0), control2: CGPoint(x: x0, y: y0 + e * 0.38)) }
            a.addLine(to: CGPoint(x: x0, y: y1 - rr))
            a.addQuadCurve(to: CGPoint(x: bx0, y: y1), control: CGPoint(x: x0, y: y1))
            a.addQuadCurve(to: sp.mid, control: sp.m0)

            b.move(to: CGPoint(x: cx, y: y0))
            b.addLine(to: CGPoint(x: x1 + e, y: y0))
            if e > 0 { b.addCurve(to: CGPoint(x: x1, y: y0 + e), control1: CGPoint(x: x1 + e * 0.38, y: y0), control2: CGPoint(x: x1, y: y0 + e * 0.38)) }
            b.addLine(to: CGPoint(x: x1, y: y1 - rr))
            b.addQuadCurve(to: CGPoint(x: bx1, y: y1), control: CGPoint(x: x1, y: y1))
            b.addQuadCurve(to: sp.mid, control: sp.m1)

        case .bottom:
            let tx0 = x0 + rr, tx1 = x1 - rr
            let sp = splitQuadMid(CGPoint(x: tx0, y: y0), CGPoint(x: cx, y: y0 - bow), CGPoint(x: tx1, y: y0))
            a.move(to: CGPoint(x: cx, y: y1))
            a.addLine(to: CGPoint(x: x0 - e, y: y1))
            if e > 0 { a.addCurve(to: CGPoint(x: x0, y: y1 - e), control1: CGPoint(x: x0 - e * 0.38, y: y1), control2: CGPoint(x: x0, y: y1 - e * 0.38)) }
            a.addLine(to: CGPoint(x: x0, y: y0 + rr))
            a.addQuadCurve(to: CGPoint(x: tx0, y: y0), control: CGPoint(x: x0, y: y0))
            a.addQuadCurve(to: sp.mid, control: sp.m0)

            b.move(to: CGPoint(x: cx, y: y1))
            b.addLine(to: CGPoint(x: x1 + e, y: y1))
            if e > 0 { b.addCurve(to: CGPoint(x: x1, y: y1 - e), control1: CGPoint(x: x1 + e * 0.38, y: y1), control2: CGPoint(x: x1, y: y1 - e * 0.38)) }
            b.addLine(to: CGPoint(x: x1, y: y0 + rr))
            b.addQuadCurve(to: CGPoint(x: tx1, y: y0), control: CGPoint(x: x1, y: y0))
            b.addQuadCurve(to: sp.mid, control: sp.m1)

        case .left:
            let ry0 = y0 + rr, ry1 = y1 - rr
            let sp = splitQuadMid(CGPoint(x: x1, y: ry0), CGPoint(x: x1 + bow, y: cy), CGPoint(x: x1, y: ry1))
            a.move(to: CGPoint(x: x0, y: cy))
            a.addLine(to: CGPoint(x: x0, y: y0 - e))
            if e > 0 { a.addCurve(to: CGPoint(x: x0 + e, y: y0), control1: CGPoint(x: x0, y: y0 - e * 0.38), control2: CGPoint(x: x0 + e * 0.38, y: y0)) }
            a.addLine(to: CGPoint(x: x1 - rr, y: y0))
            a.addQuadCurve(to: CGPoint(x: x1, y: ry0), control: CGPoint(x: x1, y: y0))
            a.addQuadCurve(to: sp.mid, control: sp.m0)

            b.move(to: CGPoint(x: x0, y: cy))
            b.addLine(to: CGPoint(x: x0, y: y1 + e))
            if e > 0 { b.addCurve(to: CGPoint(x: x0 + e, y: y1), control1: CGPoint(x: x0, y: y1 + e * 0.38), control2: CGPoint(x: x0 + e * 0.38, y: y1)) }
            b.addLine(to: CGPoint(x: x1 - rr, y: y1))
            b.addQuadCurve(to: CGPoint(x: x1, y: ry1), control: CGPoint(x: x1, y: y1))
            b.addQuadCurve(to: sp.mid, control: sp.m1)

        case .right:
            let ly0 = y0 + rr, ly1 = y1 - rr
            let sp = splitQuadMid(CGPoint(x: x0, y: ly0), CGPoint(x: x0 - bow, y: cy), CGPoint(x: x0, y: ly1))
            a.move(to: CGPoint(x: x1, y: cy))
            a.addLine(to: CGPoint(x: x1, y: y0 - e))
            if e > 0 { a.addCurve(to: CGPoint(x: x1 - e, y: y0), control1: CGPoint(x: x1, y: y0 - e * 0.38), control2: CGPoint(x: x1 - e * 0.38, y: y0)) }
            a.addLine(to: CGPoint(x: x0 + rr, y: y0))
            a.addQuadCurve(to: CGPoint(x: x0, y: ly0), control: CGPoint(x: x0, y: y0))
            a.addQuadCurve(to: sp.mid, control: sp.m0)

            b.move(to: CGPoint(x: x1, y: cy))
            b.addLine(to: CGPoint(x: x1, y: y1 + e))
            if e > 0 { b.addCurve(to: CGPoint(x: x1 - e, y: y1), control1: CGPoint(x: x1, y: y1 + e * 0.38), control2: CGPoint(x: x1 - e * 0.38, y: y1)) }
            b.addLine(to: CGPoint(x: x0 + rr, y: y1))
            b.addQuadCurve(to: CGPoint(x: x0, y: ly1), control: CGPoint(x: x0, y: y1))
            b.addQuadCurve(to: sp.mid, control: sp.m1)

        case .topFloat, .freeFloat:
            let bx0 = x0 + rr, bx1 = x1 - rr
            let sp = splitQuadMid(CGPoint(x: bx0, y: y1), CGPoint(x: cx, y: y1 + bow), CGPoint(x: bx1, y: y1))
            a.move(to: CGPoint(x: cx, y: y0))
            a.addLine(to: CGPoint(x: bx0, y: y0))
            a.addQuadCurve(to: CGPoint(x: x0, y: y0 + rr), control: CGPoint(x: x0, y: y0))
            a.addLine(to: CGPoint(x: x0, y: y1 - rr))
            a.addQuadCurve(to: CGPoint(x: bx0, y: y1), control: CGPoint(x: x0, y: y1))
            a.addQuadCurve(to: sp.mid, control: sp.m0)

            b.move(to: CGPoint(x: cx, y: y0))
            b.addLine(to: CGPoint(x: bx1, y: y0))
            b.addQuadCurve(to: CGPoint(x: x1, y: y0 + rr), control: CGPoint(x: x1, y: y0))
            b.addLine(to: CGPoint(x: x1, y: y1 - rr))
            b.addQuadCurve(to: CGPoint(x: bx1, y: y1), control: CGPoint(x: x1, y: y1))
            b.addQuadCurve(to: sp.mid, control: sp.m1)
        }
        return (a, b)
    }
}

// MARK: - 4. Pure Black OLED Surfaces (Zero Frosted Glare, Zero Shadow)

private struct MaterialAlphaKey: EnvironmentKey {
    static let defaultValue: Double = 1
}
extension EnvironmentValues {
    var materialAlpha: Double {
        get { self[MaterialAlphaKey.self] }
        set { self[MaterialAlphaKey.self] = min(1, max(0.3, newValue)) }
    }
}

@MainActor
struct HubBarSurface: View {
    let theme: HubTheme
    var body: some View {
        Color(rgb: 0x050507)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

@MainActor
struct HubSurface: View {
    let theme: HubTheme
    var accent: Color? = nil
    var coverHeight: CGFloat = 0

    init(theme: HubTheme = .oled, accent: Color? = nil, coverHeight: CGFloat = 0) {
        self.theme = theme
        self.accent = accent
        self.coverHeight = coverHeight
    }

    var body: some View {
        Color(rgb: 0x050507)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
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

// MARK: - 5. 3-Layer Silk Filament State-Synced Rim Flow (3.4 / 1.75 / 0.95pt)

/// Per-frame RGB interpolator (`cStep = min(1, dt * 8)`) + expand/collapse flow clock
/// (`1.15/s` expand, `1.40/s` collapse, strictly `0.000` at `p >= 0.94` or `idle`).
@MainActor
final class RimFlowController: ObservableObject {
    @Published private(set) var active = false
    private(set) var state: AgentVisualState = .idle
    private(set) var mode: RimFlowMode = .idle
    private var flowStart: TimeInterval = 0
    private var flowBase: Double = 0
    private var curAura: (Double, Double, Double) = AgentVisualState.idle.palette.aura
    private var curGlow: (Double, Double, Double) = AgentVisualState.idle.palette.glow
    private var curCore: (Double, Double, Double) = AgentVisualState.idle.palette.core
    private var tgtAura: (Double, Double, Double) = AgentVisualState.idle.palette.aura
    private var tgtGlow: (Double, Double, Double) = AgentVisualState.idle.palette.glow
    private var tgtCore: (Double, Double, Double) = AgentVisualState.idle.palette.core
    private var lastSample: TimeInterval = 0
    private var settleTask: Task<Void, Never>?

    struct Sample {
        let mode: RimFlowMode
        let progress: Double
        let alpha: Double
        let aura: Color
        let glow: Color
        let core: Color
    }

    func setState(_ next: AgentVisualState, pulseFlow: Bool, animated: Bool) {
        let changed = state != next
        state = next
        let p = next.palette
        tgtAura = p.aura
        tgtGlow = p.glow
        tgtCore = p.core
        if !animated {
            curAura = tgtAura; curGlow = tgtGlow; curCore = tgtCore
            stop()
            return
        }
        if next == .idle {
            mode = .idle
            scheduleStop()
        } else if pulseFlow && changed {
            trigger(.expand)
        } else if changed {
            lastSample = ProcessInfo.processInfo.systemUptime
        }
    }

    func trigger(_ nextMode: RimFlowMode, startProgress: Double = 0) {
        guard state != .idle, nextMode != .idle else { stop(); return }
        mode = nextMode
        flowBase = min(0.93, max(0, startProgress))
        flowStart = ProcessInfo.processInfo.systemUptime
        lastSample = flowStart
        active = true
        let speed = nextMode == .expand ? 1.15 : 1.40
        let remaining = max(0.05, (1.0 - flowBase) / speed)
        settleTask?.cancel()
        settleTask = Task { @MainActor [weak self] in
            do { try await Task.sleep(nanoseconds: UInt64((remaining + 0.04) * 1e9)) }
            catch { return }
            guard let self, !Task.isCancelled else { return }
            self.stop()
        }
    }

    func stop() {
        settleTask?.cancel()
        settleTask = nil
        mode = .idle
        curAura = tgtAura; curGlow = tgtGlow; curCore = tgtCore
        if active { active = false }
    }

    private func scheduleStop() {
        settleTask?.cancel()
        settleTask = nil
        if active { active = false }
    }

    func sample(at now: TimeInterval, rimMult: Double = 1.35) -> Sample? {
        guard active, mode != .idle, state != .idle else { return nil }
        let dt = min(0.032, max(0, now - lastSample))
        lastSample = now
        let cStep = min(1.0, dt * 8.0)
        func lerp(_ c: (Double, Double, Double), _ t: (Double, Double, Double)) -> (Double, Double, Double) {
            (c.0 + (t.0 - c.0) * cStep, c.1 + (t.1 - c.1) * cStep, c.2 + (t.2 - c.2) * cStep)
        }
        curAura = lerp(curAura, tgtAura)
        curGlow = lerp(curGlow, tgtGlow)
        curCore = lerp(curCore, tgtCore)
        let speed = mode == .expand ? 1.15 : 1.40
        let p = min(1.0, flowBase + max(0, now - flowStart) * speed)
        let env = rimEnvelope(p: p, rimMult: rimMult, state: state, mode: mode)
        guard env > 0 else { return nil }
        func toColor(_ t: (Double, Double, Double)) -> Color {
            Color(.sRGB, red: t.0 / 255, green: t.1 / 255, blue: t.2 / 255, opacity: 1)
        }
        return Sample(mode: mode, progress: p, alpha: env,
                      aura: toColor(curAura), glow: toColor(curGlow), core: toColor(curCore))
    }
}

/// 3-Layer Silk Filament (`3.4pt / blur 2.2`, `1.75pt / blur 0.8`, `0.95pt` sharp)
/// hugging `FluidShellShape`'s de Casteljau symmetric half-paths.
/// Renders zero pixels and runs zero timers in resting state (`opacity == 0.000`).
@MainActor
struct SilkRimView: View {
    @ObservedObject var controller: RimFlowController
    let shell: FluidShellShape
    var drawRect: CGRect? = nil
    var rimMult: Double = 1.35
    var widthMult: CGFloat = 1.0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if controller.active && !reduceMotion {
            TimelineView(.animation(minimumInterval: 1.0 / 60, paused: !controller.active)) { _ in
                if let sample = controller.sample(at: ProcessInfo.processInfo.systemUptime, rimMult: rimMult) {
                    GeometryReader { geo in
                        let rect = drawRect ?? CGRect(origin: .zero, size: geo.size)
                        if !rect.isEmpty {
                        let (rimA, rimB) = shell.rimHalfPaths(in: rect)
                        let segFrac: CGFloat = 0.34
                        let coreFrac: CGFloat = segFrac * 0.68
                        let p = CGFloat(sample.progress)
                        let pos = sample.mode == .expand
                            ? (p * (1 + segFrac) - segFrac)
                            : ((1 - p) * (1 + segFrac) - segFrac)
                        let from = max(0, min(1, pos))
                        let to = max(0, min(1, pos + segFrac))
                        let coreFrom = max(0, min(1, pos + segFrac * 0.16))
                        let coreTo = max(0, min(1, pos + segFrac * 0.16 + coreFrac))
                        let aAura = min(0.65, max(0, sample.alpha * 0.42))
                        let aGlow = min(1.0, max(0, sample.alpha * 0.92))
                        let aCore = min(1.0, max(0, sample.alpha * 0.98))
                        let styleAura = StrokeStyle(lineWidth: 3.4 * widthMult, lineCap: .round, lineJoin: .round)
                        let styleGlow = StrokeStyle(lineWidth: 1.75 * widthMult, lineCap: .round, lineJoin: .round)
                        let styleCore = StrokeStyle(lineWidth: 0.95 * widthMult, lineCap: .round, lineJoin: .round)

                        ZStack {
                            if to > from {
                                rimA.trimmedPath(from: from, to: to).stroke(sample.aura, style: styleAura)
                                    .blur(radius: 2.2).opacity(aAura)
                                rimB.trimmedPath(from: from, to: to).stroke(sample.aura, style: styleAura)
                                    .blur(radius: 2.2).opacity(aAura)
                                rimA.trimmedPath(from: from, to: to).stroke(sample.glow, style: styleGlow)
                                    .blur(radius: 0.8).opacity(aGlow)
                                rimB.trimmedPath(from: from, to: to).stroke(sample.glow, style: styleGlow)
                                    .blur(radius: 0.8).opacity(aGlow)
                            }
                            if coreTo > coreFrom {
                                rimA.trimmedPath(from: coreFrom, to: coreTo).stroke(sample.core, style: styleCore)
                                    .opacity(aCore)
                                rimB.trimmedPath(from: coreFrom, to: coreTo).stroke(sample.core, style: styleCore)
                                    .opacity(aCore)
                            }
                        }
                        }
                    }
                }
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

/// Legacy wrapper kept for strip/notch surfaces — delegates exclusively to `SilkRimView`
/// so zero wide blurry resting bands ever render.
@MainActor
struct IslandRim: View {
    @ObservedObject var hub: HubState
    let shell: FluidShellShape

    var body: some View {
        if !hub.muted && !hub.panelAsleep && hub.rimMotionAllowed {
            SilkRimView(controller: hub.rimController, shell: shell)
        }
    }
}

// MARK: - 6. Palette Utility & Pure Flat Setting Controls

enum Palette {
    static func isLight(_ color: NSColor) -> Bool {
        guard let c = color.usingColorSpace(.sRGB) else { return false }
        func linear(_ v: CGFloat) -> Double {
            let x = Double(v)
            return x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear(c.redComponent) + 0.7152 * linear(c.greenComponent) + 0.0722 * linear(c.blueComponent) > 0.179
    }
}

struct SettingSegments<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [(Value, String)]
    let theme: HubTheme
    var symbols: [String] = []
    @Namespace private var highlight
    @State private var hover: Value?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("advancedMotion") private var motion = true

    private func item(_ index: Int) -> some View {
        let (value, label) = options[index]
        let selected = selection == value
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return Button {
            if !selected { selection = value }
        } label: {
            HStack(spacing: 4) {
                if symbols.indices.contains(index) {
                    Image(systemName: symbols[index]).font(.system(size: 11)).accessibilityHidden(true)
                }
                Text(label).font(.system(size: 12, weight: selected ? .semibold : .regular))
                    .lineLimit(1).minimumScaleFactor(0.8)
            }
            .foregroundColor(theme.ink)
            .opacity(selected || hover == value ? 1 : 0.72)
            .frame(maxWidth: .infinity, minHeight: 26)
            .background {
                if selected {
                    shape.fill(Color(rgb: 0x1C1F2A))
                        .overlay(shape.strokeBorder(Color.white.opacity(0.16), lineWidth: 0.85))
                        .matchedGeometryEffect(id: "selection", in: highlight)
                } else if hover == value {
                    shape.fill(Color.white.opacity(0.06))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { inside in
            if inside { hover = value } else if hover == value { hover = nil }
        }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    var body: some View {
        let trackShape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        return HStack(spacing: 10) {
            Text(title).fixedSize().accessibilityHidden(true)
            Spacer(minLength: 0)
            HStack(spacing: 2) {
                ForEach(options.indices, id: \.self) { item($0) }
            }
            .padding(3)
            .frame(maxWidth: options.count == 2 ? 168 : 340)
            .layoutPriority(1)
            .background(Color(rgb: 0x07070B), in: trackShape)
            .overlay(trackShape.strokeBorder(Color.white.opacity(0.09), lineWidth: 0.9))
            .animation(motion && !reduceMotion ? .easeOut(duration: 0.15) : nil, value: selection)
            .onMoveCommand { direction in
                guard let index = options.firstIndex(where: { $0.0 == selection }),
                      direction == .left || direction == .right else { return }
                let next = index + (direction == .right ? 1 : -1)
                if options.indices.contains(next) { selection = options[next].0 }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(Text(title))
        }
    }
}

struct SettingSwitch: View {
    let title: String
    @Binding var isOn: Bool

    var body: some View {
        HStack(spacing: 10) {
            Text(title).frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle()).onTapGesture { isOn.toggle() }
                .accessibilityHidden(true)
            Toggle(title, isOn: $isOn).labelsHidden().toggleStyle(.switch).controlSize(.small)
        }
        .frame(minHeight: 24)
    }
}

struct SettingSlider: View {
    @Environment(\.hubButton) private var accent
    let title: String
    @Binding var value: Double
    let limits: ClosedRange<Double>
    var step: Double = 0.01
    var readout: String? = nil
    var tint: Color? = nil

    private var position: Binding<Double> {
        Binding(get: { min(limits.upperBound, max(limits.lowerBound, value)) }, set: { raw in
            let increment = ((raw - limits.lowerBound) / step).rounded()
            let next = min(limits.upperBound, max(limits.lowerBound, limits.lowerBound + increment * step))
            if abs(next - value) > 0.000001 { value = next }
        })
    }
    var body: some View {
        let label = readout ?? String(format: "%.0f%%", value * 100)
        return HStack(spacing: 10) {
            Text(title).frame(width: 98, alignment: .leading).accessibilityHidden(true)
            Group {
                if limits.upperBound - limits.lowerBound <= 6 * step {
                    Slider(value: position, in: limits, step: step)
                } else {
                    Slider(value: position, in: limits)
                }
            }
            .tint(tint ?? accent ?? Color(rgb: 0x38BDF8))
            .accessibilityLabel(Text(title))
            .accessibilityValue(Text(label))
            Text(label).font(.system(size: 12, weight: .medium)).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.88)
                .frame(width: 66, alignment: .trailing).accessibilityHidden(true)
        }
    }
}

private struct HubButtonKey: EnvironmentKey { static let defaultValue: Color? = nil }
extension EnvironmentValues {
    var hubButton: Color? {
        get { self[HubButtonKey.self] }
        set { self[HubButtonKey.self] = newValue }
    }
}

struct HubPrimary: ViewModifier {
    @Environment(\.hubButton) var custom
    func body(content: Content) -> some View {
        let fill = custom ?? Color.white
        content.buttonStyle(.borderedProminent).tint(fill)
            .foregroundColor(Palette.isLight(NSColor(fill)) ? Color(rgb: 0x050507) : .white)
    }
}

@MainActor struct PopupControls: View {
    @ObservedObject var hub: HubState
    @AppStorage("popupScale") private var size = 1.0

    private func reset() {
        size = 1
        hub.setAdjustments([.enter: 70, .leave: 150, .dismiss: 0])
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack {
                Text("弹窗与聊天").font(.headline)
                Spacer()
                Button("重置滑块", action: reset).buttonStyle(.link)
            }
            SettingSlider(title: "弹窗大小", value: $size, limits: 0.9...1.4)
        }.onChange(of: size) { _ in hub.layout() }
    }
}
