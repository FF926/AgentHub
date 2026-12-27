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
}
