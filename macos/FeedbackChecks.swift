import AppKit
import SwiftUI

/// Deterministic native --smoke-test checks. Exercise intermediate frames
/// without sleeping the UI thread or depending on the runner's refresh rate.
@MainActor
enum FeedbackChecks {
    static func run() throws {
        let motionError = HubClient.Failure(message: "消息动效时间或降级策略异常。")
        guard let jump = NoticePulse(seq: 1, effect: "bounce", policy: .normal, start: 1),
              let breathe = NoticePulse(seq: 2, effect: "breathe", policy: .normal, start: 1),
              NoticePulse(seq: 3, effect: "off", policy: .normal) == nil,
              NoticePulse(seq: 3, effect: "bounce", policy: .economical) == nil,
              NoticePulse(seq: 3, effect: "breathe", policy: .still) == nil,
              jump.sample(at: 1) == .init(), jump.sample(at: 160_000_001).lift > 3,
              breathe.sample(at: 750_000_001).glow > 0.99,
              breathe.sample(at: 750_000_001).lift == 0,
              jump.sample(at: 3_000_000_001) == .init(),
              breathe.sample(at: 3_000_000_001) == .init() else { throw motionError }

        let quotaError = HubClient.Failure(message: "额度预警颜色或多周期显示异常。")
        let red = Color(rgb: 0xff646d), yellow = Color(rgb: 0xffd45f)
        guard readingTint(.percent(0)) == red, readingTint(.percent(10)) == red,
              readingTint(.percent(11)) == yellow, readingTint(.percent(25)) == yellow,
              readingTint(.percent(26)) == .running, readingTint(nil) == .dim,
              readingTint(.amount(0)) == red, readingTint(.amount(1)) == .sky else { throw quotaError }
        var item = AgentInfo(agent: "Codex", quota: 60, weekly: 42)
        guard item.leading == .percent(60), item.stripValue == "60%" else { throw quotaError }
        item.weekly = 10
        guard item.leading == .percent(10), item.stripValue == "周 10%" else { throw quotaError }
        item.quota = 8
        guard item.leading == .percent(8), item.stripValue == "8%" else { throw quotaError }
        item.resetAt = 1
        guard item.leading == .percent(10) else { throw quotaError }
        item.weeklyResetAt = 1
        guard item.leading == nil, item.stripValue == nil else { throw quotaError }

        let surfaceError = HubClient.Failure(message: "收起裁剪锚点或不透明度异常。")
        let rect = CGRect(x: 8, y: 4, width: 480, height: 320)
        for placement in Placement.allCases {
            for frame in 0...16 {
                let progress = CGFloat(16 - frame) / 16
                let clip = PanelReveal(placement: placement, progress: progress)
                let part = clip.visible(in: rect)
                let edge = placement == .right ? part.maxX == rect.maxX : part.minX == rect.minX
                guard edge, part.minY == rect.minY,
                      part.width * part.height == rect.width * rect.height * progress else { throw surfaceError }
            }
            // Sample the center while still inside the moving edge. A faded
            // or prematurely transparent card would reveal the window below.
            let clip = PanelReveal(placement: placement, progress: 0.625)
            let sample = Color.shell.frame(width: 80, height: 80).clipShape(clip)
            guard let image = ImageRenderer(content: sample).cgImage,
                  let center = NSBitmapImageRep(cgImage: image).colorAt(x: image.width / 2, y: image.height / 2),
                  center.alphaComponent > 0.99 else { throw surfaceError }
        }
        print("AgentHub macOS pulse timing, low quota thresholds and opaque collapse clips passed")
    }
}
