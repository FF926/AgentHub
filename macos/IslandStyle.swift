import AppKit
import SwiftUI

// Both dark surfaces use the same status colours and rim geometry.
enum HubTheme: Int, CaseIterable, Identifiable {
    case oled = 0, nativeDark

    var id: Int { rawValue }
    static let storageKey = "appearanceThemeV2"
    static func saved(in defaults: UserDefaults = .standard) -> HubTheme {
        HubTheme(rawValue: defaults.integer(forKey: storageKey)) ?? .oled
    }

    var name: String { self == .oled ? "纯黑 OLED" : "原生暗黑" }
    var scheme: ColorScheme { .dark }
    var buttonInk: Color { Color(rgb: 0x050507) }
    var customBase: Color? { nil }
    var backdrop: Color { Color(rgb: self == .oled ? 0x050507 : 0x1C1C1E) }
    var base: Color { Color(rgb: self == .oled ? 0x000000 : 0x1C1C1E) }
    var cardSurface: Color { Color(rgb: self == .oled ? 0x0D0D12 : 0x28282B) }
    var inputSurface: Color { Color(rgb: self == .oled ? 0x15151D : 0x323236) }
    var send: Color { Color(rgb: 0xFFFFFF) }
    var ink: Color { Color(rgb: 0xF5F7FA) }
    var secondaryInk: Color { Color(rgb: 0x9FA8B8) }
    var tertiaryInk: Color { Color(rgb: 0x858DA0) }
    var controlTint: Color { .actionBlue }
    var settingsFill: Color { Color(rgb: self == .oled ? 0x0D0D12 : 0x29292C) }
}

// MARK: - 2. Single Color Truth (`STATE_PALETTE`) & Monotonic Zero-Tail-Flash Envelope

enum AgentVisualState: String, CaseIterable, Equatable, Hashable {
    case idle
    case thinking
    case running
    case pending
    case highRisk = "high-risk"
    case question, unread, done, error

    struct PaletteSpec: Equatable {
        let label: String
        let hex: UInt32
        let glowHex: UInt32
        let coreHex: UInt32
        let sd: [UInt32]

        init(_ label: String, _ hex: UInt32, _ glow: UInt32, _ core: UInt32, particles: Bool = true) {
            self.label = label
            self.hex = hex
            glowHex = glow
            coreHex = core
            sd = particles ? [hex, glow, core, 0xFFFFFF] : []
        }
        private func components(_ rgb: UInt32) -> (Double, Double, Double) {
            (Double((rgb >> 16) & 255), Double((rgb >> 8) & 255), Double(rgb & 255))
        }
        var aura: (Double, Double, Double) { components(hex) }
        var glow: (Double, Double, Double) { components(glowHex) }
        var core: (Double, Double, Double) { components(coreHex) }
        var color: Color { Color(rgb: hex) }
        var highlight: Color { Color(rgb: glowHex) }
    }

    var palette: PaletteSpec {
        switch self {
        case .thinking, .running: return PaletteSpec("活跃", 0x0A84FF, 0x38BDF8, 0xE0F2FE)
        case .unread: return PaletteSpec("待回复 · 未读", 0xBF5AF2, 0xD98BFF, 0xF5E1FF)
        case .question: return PaletteSpec("待回答", 0x22D3EE, 0x67E8F9, 0xECFEFF)
        case .pending: return PaletteSpec("待审批", 0xF59E0B, 0xFBBF24, 0xFEF3C7)
        case .highRisk: return PaletteSpec("高危审批", 0xFF453A, 0xFF6961, 0xFFE4E6)
        case .done: return PaletteSpec("已完成", 0x30D158, 0x52E0A6, 0xDCFCE7)
        case .error: return PaletteSpec("异常", 0xFF453A, 0xFF6961, 0xFFE4E6, particles: false)
        case .idle: return PaletteSpec("无会话", 0x636366, 0x8E8E93, 0xE5E5EA, particles: false)
        }
    }

    var priority: Int {
        switch self {
        case .highRisk: return 8
        case .pending: return 7
        case .question: return 6
        case .unread: return 5
        case .thinking, .running: return 4
        case .error: return 3
        case .done: return 2
        case .idle: return 0
        }
    }

    /// `idle` and `error` strictly stop all animation loops (zero CPU/GPU wakeups).
    var isActive: Bool { self != .idle && self != .error }

    static func from(session: Session) -> AgentVisualState {
        switch session.status {
        case "approval":
            let highRisk = session.highRisk == true ||
                session.risk?.lowercased() == "high" || session.severity?.lowercased() == "high"
            return highRisk ? .highRisk : .pending
        case "question":
            return .question
        case "running":
            return .running
        case "done":
            return session.showsCompletion ? .done : .running
        case "error":
            return .error
        case "stale" where session.liveHook != true:
            return .error
        default:
            return .idle
        }
    }
}

enum RimFlowMode: Equatable {
    case idle, expand, collapse

    func speed(at multiplier: Double) -> Double {
        (self == .collapse ? 1.42 : 1.18) * SilkSpeed.clamped(multiplier)
    }
}

/// 100% reproduces the prototype. Sample once per pass so a settings change
/// never moves a travelling filament backward or changes its stop time.
enum SilkSpeed {
    static let key = "silkSpeed"
    static let normal = 0.60
    static let limits = 0.25...1.50
    static func clamped(_ value: Double) -> Double {
        value.isFinite ? min(limits.upperBound, max(limits.lowerBound, value)) : normal
    }
    static var saved: Double {
        clamped(UserDefaults.standard.object(forKey: key) as? Double ?? normal)
    }
}

@inline(__always)
func smoothstep(_ e0: Double, _ e1: Double, _ x: Double) -> Double {
    let t = min(1, max(0, (x - e0) / max(1e-5, e1 - e0)))
    return t * t * (3 - 2 * t)
}

/// Exact monotonic envelope from `agenthub_motion_system.html`:
/// strictly `0.000` for `p >= 0.94`, `alpha < 0.002`, `idle` state, or `idle` mode.
func rimEnvelope(p: Double, rimMult: Double = 1.3, state: AgentVisualState, mode: RimFlowMode) -> Double {
    guard state != .idle, mode != .idle, rimMult > 0.01, p < 0.94 else { return 0 }
    let cp = min(1, max(0, p))
    let headFade = smoothstep(0.0, 0.14, cp)
    let tailFade = 1.0 - smoothstep(0.72, 0.94, cp)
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

private extension Path {
    // A tangent quarter circle. The same operation works in either direction,
    // so the clip, pointer hit area and the two rim halves share the same arcs.
    mutating func quarterTurn(via corner: CGPoint, to end: CGPoint) {
        guard let start = currentPoint, start != end else { return }
        let k: CGFloat = 0.5522847498307936
        func handle(_ p: CGPoint) -> CGPoint {
            CGPoint(x: p.x + (corner.x - p.x) * k, y: p.y + (corner.y - p.y) * k)
        }
        addCurve(to: end, control1: handle(start), control2: handle(end))
    }
}

/// Unified shell contour for all 6 forms with tangent shoulders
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
            p.quarterTurn(via: CGPoint(x: x0, y: y0), to: CGPoint(x: x0, y: y0 + e))
            p.addLine(to: CGPoint(x: x0, y: y1 - rr))
            p.quarterTurn(via: CGPoint(x: x0, y: y1), to: CGPoint(x: bx0, y: y1))
            p.addQuadCurve(to: CGPoint(x: bx1, y: y1), control: CGPoint(x: cx, y: y1 + bow))
            p.quarterTurn(via: CGPoint(x: x1, y: y1), to: CGPoint(x: x1, y: y1 - rr))
            p.addLine(to: CGPoint(x: x1, y: y0 + e))
            p.quarterTurn(via: CGPoint(x: x1, y: y0), to: CGPoint(x: x1 + e, y: y0))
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

    /// The HTML uses 32% of either half-path, bounded to 60...230 points.
    /// A unit quadratic corner measures 1.6232 and a cubic ear 1.6013.
    /// Ignore the transient bow here to avoid flattening both paths on every frame.
    func rimSegmentFraction(in rect: CGRect) -> CGFloat {
        let radius = min(cornerR, rect.width * 0.5, rect.height * 0.5)
        let corners: CGFloat = form.hasEars ? 1 : 2
        let ear = form.hasEars ? max(0, earR) : 0
        let lower: CGFloat = form == .notch ? .pi / 2 : 1.623225
        let upper: CGFloat = form == .notch ? .pi / 2 : 1.601321
        let length = max(1, rect.width + rect.height - (2 - lower) * radius * corners + upper * ear)
        return min(230, max(60, length * 0.32)) / length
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
            a.quarterTurn(via: CGPoint(x: x0, y: y0), to: CGPoint(x: x0, y: y0 + e))
            a.addLine(to: CGPoint(x: x0, y: y1 - rr))
            a.quarterTurn(via: CGPoint(x: x0, y: y1), to: CGPoint(x: bx0, y: y1))
            a.addQuadCurve(to: sp.mid, control: sp.m0)

            b.move(to: CGPoint(x: cx, y: y0))
            b.addLine(to: CGPoint(x: x1 + e, y: y0))
            b.quarterTurn(via: CGPoint(x: x1, y: y0), to: CGPoint(x: x1, y: y0 + e))
            b.addLine(to: CGPoint(x: x1, y: y1 - rr))
            b.quarterTurn(via: CGPoint(x: x1, y: y1), to: CGPoint(x: bx1, y: y1))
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
    @Environment(\.materialAlpha) private var alpha
    let theme: HubTheme
    var body: some View {
        theme.backdrop.opacity(alpha)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

@MainActor
struct HubSurface: View {
    @Environment(\.materialAlpha) private var alpha
    let theme: HubTheme
    var accent: Color? = nil
    var coverHeight: CGFloat = 0

    init(theme: HubTheme = .oled, accent: Color? = nil, coverHeight: CGFloat = 0) {
        self.theme = theme
        self.accent = accent
        self.coverHeight = coverHeight
    }

    var body: some View {
        theme.backdrop.opacity(alpha)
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

/// Per-frame RGB interpolator (`cStep = min(1, dt * 9)`) + expand/collapse flow clock
/// at the selected speed. Stop scheduling frames at 94% or on idle.
@MainActor
final class RimFlowController: ObservableObject {
    @Published private(set) var active = false
    private(set) var state: AgentVisualState = .idle
    private(set) var mode: RimFlowMode = .idle
    private var flowStart: TimeInterval = 0
    private var flowBase: Double = 0
    private var rate: Double = 0
    private(set) var fixedFrame = false
    private var curAura: (Double, Double, Double) = AgentVisualState.idle.palette.aura
    private var curGlow: (Double, Double, Double) = AgentVisualState.idle.palette.glow
    private var curCore: (Double, Double, Double) = AgentVisualState.idle.palette.core
    private var tgtAura: (Double, Double, Double) = AgentVisualState.idle.palette.aura
    private var tgtGlow: (Double, Double, Double) = AgentVisualState.idle.palette.glow
    private var tgtCore: (Double, Double, Double) = AgentVisualState.idle.palette.core
    private var lastSample: TimeInterval = 0
    private var settleTask: Task<Void, Never>?
    private var restingState: AgentVisualState?

    struct Sample {
        let mode: RimFlowMode
        let progress: Double
        let alpha: Double
        let aura: Color
        let glow: Color
        let core: Color
    }

    func setState(_ next: AgentVisualState, pulseFlow: Bool, animated: Bool) {
        restingState = nil
        let changed = state != next
        state = next
        let p = next.palette
        tgtAura = p.aura
        tgtGlow = p.glow
        tgtCore = p.core
        if !animated || next == .idle {
            stop()
        } else if pulseFlow && changed {
            trigger(.expand)
        } else if changed {
            lastSample = ProcessInfo.processInfo.systemUptime
        }
    }

    // Polling can continue while the window closes. Preserve the outgoing
    // screen's colour for the reverse pass, then adopt the latest strip state.
    func settleAfterCollapse(to next: AgentVisualState) {
        guard mode == .collapse else { return }
        restingState = next
    }

    // Preserve the visible head while the user scrubs the speed slider.
    // An expired pass starts a fresh preview even if its timer has not fired.
    func retimePreview(speed: Double, now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        let distance = flowBase + max(0, now - flowStart) * rate
        let resume = active && mode == .expand && distance < 0.94
        trigger(.expand, startProgress: resume ? distance : 0, speed: speed, now: now)
    }

    func trigger(_ nextMode: RimFlowMode, startProgress: Double = 0, fixedFrame: Bool = false,
                 speed: Double = SilkSpeed.saved, now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        guard state != .idle, nextMode != .idle else { stop(); return }
        restingState = nil
        mode = nextMode
        flowBase = min(0.94, max(0, startProgress))
        flowStart = now
        rate = nextMode.speed(at: speed)
        lastSample = flowStart
        self.fixedFrame = fixedFrame
        active = true
        settleTask?.cancel()
        if fixedFrame { return }
        let remaining = max(0.05, (0.94 - flowBase) / rate)
        settleTask = Task { @MainActor [weak self] in
            do { try await Task.sleep(nanoseconds: UInt64(remaining * 1e9)) }
            catch { return }
            guard let self, !Task.isCancelled else { return }
            self.stop()
        }
    }

    func stop() {
        settleTask?.cancel()
        settleTask = nil
        mode = .idle
        fixedFrame = false
        if let next = restingState {
            restingState = nil
            state = next
            tgtAura = next.palette.aura
            tgtGlow = next.palette.glow
            tgtCore = next.palette.core
        }
        curAura = tgtAura; curGlow = tgtGlow; curCore = tgtCore
        if active { active = false }
    }

    func sample(at now: TimeInterval, rimMult: Double = 1.3) -> Sample? {
        guard active, mode != .idle, state != .idle else { return nil }
        let dt = min(0.032, max(0, now - lastSample))
        lastSample = now
        let cStep = min(1.0, dt * 9.0)
        func lerp(_ c: (Double, Double, Double), _ t: (Double, Double, Double)) -> (Double, Double, Double) {
            (c.0 + (t.0 - c.0) * cStep, c.1 + (t.1 - c.1) * cStep, c.2 + (t.2 - c.2) * cStep)
        }
        curAura = lerp(curAura, tgtAura)
        curGlow = lerp(curGlow, tgtGlow)
        curCore = lerp(curCore, tgtCore)
        let p = fixedFrame ? flowBase : min(1.0, flowBase + max(0, now - flowStart) * rate)
        let env = rimEnvelope(p: p, rimMult: rimMult, state: state, mode: mode)
        guard env > 0 else { return nil }
        func toColor(_ t: (Double, Double, Double)) -> Color {
            Color(.sRGB, red: t.0 / 255, green: t.1 / 255, blue: t.2 / 255, opacity: 1)
        }
        return Sample(mode: mode, progress: p, alpha: env,
                      aura: toColor(curAura), glow: toColor(curGlow), core: toColor(curCore))
    }
}

// Keep the layer as large as the shell. A trimmed filament on a straight
// vertical or horizontal edge can have zero width or height on its own.
private struct RimSegment: Shape {
    let left, right: Path
    let from, to: CGFloat

    func path(in rect: CGRect) -> Path {
        let lower = max(0, from), upper = min(1, to)
        guard upper > lower else { return Path() }
        var result = Path()
        result.addPath(left.trimmedPath(from: lower, to: upper))
        result.addPath(right.trimmedPath(from: lower, to: upper))
        return result
    }
}

@MainActor
struct SilkRimView: View {
    @ObservedObject var controller: RimFlowController
    let shell: FluidShellShape
    var drawRect: CGRect? = nil
    // The expanding panel already has a display clock. Sharing its timestamp
    // keeps the light on the moving contour and avoids nested animation loops.
    var panelTime: TimeInterval? = nil
    @AppStorage("silkIntensity") private var rimMult = 1.3
    @AppStorage("silkWidth") private var widthMult = 1.0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @ViewBuilder private func filament(at time: TimeInterval) -> some View {
        if let sample = controller.sample(at: time, rimMult: min(1.6, max(0.5, rimMult))) {
            GeometryReader { geo in
                let bounds = drawRect ?? CGRect(origin: .zero, size: geo.size)
                let width = CGFloat(min(1.6, max(0.6, widthMult)))
                let inset = 0.6 * width
                if bounds.width > 2 * inset && bounds.height > 2 * inset {
                    let rect = bounds.insetBy(dx: inset, dy: inset)
                    let (a, b) = shell.rimHalfPaths(in: rect)
                    let length = shell.rimSegmentFraction(in: rect)
                    let p = CGFloat(sample.progress)
                    let start = (sample.mode == .expand ? p : 1 - p) * (1 + length) - length
                    let outer = RimSegment(left: a, right: b, from: start, to: start + length)
                    let core = RimSegment(left: a, right: b, from: start + 0.16 * length, to: start + 0.84 * length)
                    ZStack {
                        outer.stroke(sample.aura, style: StrokeStyle(lineWidth: 3.4 * width, lineCap: .round, lineJoin: .round))
                            .blur(radius: 2.2).opacity(min(0.68, sample.alpha * 0.44))
                        outer.stroke(sample.glow, style: StrokeStyle(lineWidth: 1.75 * width, lineCap: .round, lineJoin: .round))
                            .blur(radius: 0.8).opacity(min(1, sample.alpha * 0.92))
                        core.stroke(sample.core, style: StrokeStyle(lineWidth: 0.95 * width, lineCap: .round, lineJoin: .round))
                            .opacity(min(1, sample.alpha * 0.98))
                    }
                    .frame(width: geo.size.width, height: geo.size.height)
                }
            }
        }
    }

    var body: some View {
        if controller.active && (!reduceMotion || controller.fixedFrame) {
            Group {
                if let time = panelTime {
                    filament(at: time)
                } else {
                    TimelineView(.animation(minimumInterval: 1.0 / 60, paused: !controller.active)) { _ in
                        filament(at: ProcessInfo.processInfo.systemUptime)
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
    @AppStorage("contrastBorder") private var contrastBorder = false
    @ObservedObject var hub: HubState
    let shell: FluidShellShape

    var body: some View {
        if contrastBorder {
            shell.stroke(Color.white.opacity(0.24), lineWidth: 1).allowsHitTesting(false).accessibilityHidden(true)
        }
        if hub.allowsRim {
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
        let fill = custom ?? Color.actionBlue
        content.buttonStyle(.borderedProminent).tint(fill)
            .foregroundColor(Palette.isLight(NSColor(fill)) ? Color(rgb: 0x050507) : .white)
    }
}

@MainActor struct PopupControls: View {
    @ObservedObject var hub: HubState
    @Binding var size: Double
    @AppStorage("chatAvatars") private var avatars = true
    @AppStorage("chatPetAvatar") private var petAvatar = false

    var body: some View {
        SettingSlider(title: "弹窗大小", value: $size, limits: 0.9...1.4)
            .onChange(of: size) { _ in hub.layout() }
            .settingRow()
        SettingSwitch(title: "显示聊天头像", isOn: $avatars).settingRow()
        SettingSwitch(title: "用桌宠作为智能体头像", isOn: $petAvatar)
            .disabled(!avatars).settingRow()
    }
}
