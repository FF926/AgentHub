import Foundation
import AppKit

/// Exercises the same projections and navigation paths as the live bar.
/// Only --smoke-test calls this, with in-memory demonstration sessions.
@MainActor
enum IslandChecks {
    static func run(_ demo: Snapshot) throws {
        let fail = HubClient.Failure(message: "灵动岛状态、点击目标或移入预览异常。")
        guard demo.demo, let question = demo.nextWaiting,
              let first = IslandActivity(demo), first.phase == .question,
              first.key == question.key, let initialPet = demo.pet else { throw fail }
        let motion = HubState(muted: false)
        motion.rimMotionAllowed = true
        motion.receive(demo, alert: false)
        let rim = motion.rimController
        motion.open(.start)
        guard rim.active, rim.mode == .expand, rim.state == .running else { throw fail }
        rim.stop()
        motion.open(.usage)
        guard rim.active, rim.mode == .expand, rim.state == .done else { throw fail }
        rim.stop()
        motion.open(.interaction(question.key), automatic: true)
        guard rim.active, rim.state == .question else { throw fail }
        motion.open(.start)
        rim.stop()
        motion.filter = 2
        motion.open(.list)
        guard rim.active, rim.state == .running else { throw fail }
        motion.open(.usage)
        rim.stop()
        var refreshing = demo
        refreshing.refreshing = true
        motion.receive(refreshing, alert: false)
        refreshing.refreshing = false
        motion.receive(refreshing, alert: false)
        guard rim.active, rim.state == .done else { throw fail }
        motion.collapse()
        motion.receive(demo, alert: false)
        guard rim.active, rim.mode == .collapse, rim.state == .done else { throw fail }
        rim.stop()
        guard !rim.active, rim.state == motion.foregroundVisualState else { throw fail }
        motion.open(.start)
        motion.rimMotionAllowed = false
        motion.open(.usage)
        guard !rim.active, rim.state == .done else { throw fail }
        motion.rimMotionAllowed = true
        motion.open(.start)
        motion.panelAsleep = true
        guard !rim.active else { throw fail }
        let check = HubState(muted: true)
        check.receive(demo, alert: false)
        check.preferList(question.agent)
        guard check.filter == 1, !check.listRows.isEmpty,
              check.listRows.allSatisfy({ $0.agent == question.agent && $0.pending }) else { throw fail }
        check.preferList("Unavailable")
        guard check.filter == 0, check.listRows.isEmpty else { throw fail }
        let probe = HubState(muted: true)
        var labelled = demo
        labelled.notifications?.showUsage = true
        let shown = StripMetrics(labelled)
        var many = labelled
        let extra = ["Cursor", "OpenCode", "Cursor", "Gemini CLI"].map { AgentInfo(agent: $0, quota: 66) }
        many.providers = labelled.agents + extra
        let crowded = StripMetrics(many)
        guard crowded.agents.count == 6, Set(crowded.agents.map(\.agent)).count == 6,
              crowded.sessions.count <= 6, many.visibleAgents.count == 7,
              crowded.agents.contains(where: { $0.agent == question.agent }) else { throw fail }
        var disabled = labelled
        disabled.notifications?.island = false
        let classic = StripMetrics(disabled)
        guard classic.activity == nil, classic.sessions.isEmpty,
              classic.notchWidths.count == classic.agents.count,
              shown.agents.count == 4, !shown.sessions.isEmpty,
              shown.sessions.map(\.key) == labelled.sorted.prefix(6).map(\.key),
              shown.notchWidths == Array(repeating: CGFloat(34), count: shown.sessions.count),
              StripMetrics.horizontalSize == CGSize(width: 468, height: 62),
              StripMetrics.verticalSize == CGSize(width: 64, height: 368) else { throw fail }

        for (state, expectedPose) in [("running", 1), ("approval", 7), ("question", 4), ("done", 5)] {
            guard let row = demo.sessions.first(where: { $0.status == state }) else { throw fail }
            var data = demo
            data.notifications?.showUsage = true
            data.pet = PetStatus(pose: UInt8(expectedPose), cue: row.request, count: row.pending ? 1 : 0,
                                 running: state == "running" ? 1 : 0, theme: initialPet.theme,
                                 mode: initialPet.mode, name: initialPet.name, revision: initialPet.revision,
                                 hasCustom: initialPet.hasCustom, state: state, id: row.id, request: row.request)
            let metrics = StripMetrics(data)
            guard let activity = metrics.activity, activity.key == row.key,
                  activity.phase.rawValue == state, activity.agent == row.agent,
                  metrics.sessions.map(\.key) == shown.sessions.map(\.key),
                  metrics.notchWidths == shown.notchWidths else { throw fail }
            for mode in 0...3 {
                let active = (state == "running" && [2, 3].contains(mode)) ||
                    (["question", "approval"].contains(state) && [1, 3].contains(mode))
                for (size, width) in [4, 8, 13].enumerated() {
                    let radius = activity.phase.breathRadius(when: mode, size: size)
                    guard radius == (active ? CGFloat(width) : nil) else { throw fail }
                }
            }
            if state == "running" {
                guard activity.fraction == "3/5", activity.progress == 0.6 else { throw fail }
            } else if activity.fraction != nil || activity.progress != nil { throw fail }
            var tiny = data
            tiny.notifications?.showUsage = false
            tiny.notifications?.showCounts = false
            let compact = StripMetrics(tiny)
            guard !compact.showUsage, metrics.showUsage, compact.notchWidths == metrics.notchWidths,
                  compact.activity?.fraction == nil, compact.activity?.progress == activity.progress,
                  compact.agents.count == metrics.agents.count else { throw fail }
            var stale = data
            stale.pet?.request = "replaced-request"
            probe.receive(stale, alert: false)
            probe.openIsland(activity)
            guard !probe.expanded, probe.strip.activity == nil else { throw fail }
            probe.receive(data, alert: false)
            probe.openIsland(activity)
            let expected: Page = row.interactive ? .interaction(row.key) : .detail(row.key)
            guard probe.expanded, probe.page == expected, probe.drafts.isEmpty, probe.choices.isEmpty,
                  try HubClient.snapshot().pending == demo.pending else { throw fail }
            probe.collapse()
        }

        guard Palette.isLight(.white), !Palette.isLight(.black),
              Palette.isLight(NSColor(srgbRed:1,green:0.9,blue:0.3,alpha:1)) else { throw fail }
        // Older unread completions must not steal a click on a working pet.
        guard let running = demo.sessions.first(where: { $0.status == "running" }),
              let done = demo.sessions.first(where: { $0.status == "done" }) else { throw fail }
        let pet = HubState(muted: true)
        let event = HubAlert(id: done.id, request: done.request, kind: "done", seq: 1)
        var sample = Snapshot(sessions: [running, done], notice: "", revision: 1, demo: false,
                              watching: true, pet: disabled.pet, notifications: disabled.notifications,
                              alerts: [], alertSeq: 0)
        guard event.resolve(sample)==nil else {throw HubClient.Failure(message:"断开的桌面会话仍可触发完成通知。")}
        sample.desktop = try JSONDecoder().decode(Snapshot.Desktop.self, from:
            Data(#"{"agyInstalled":true,"agyConnected":true,"zcodeConnected":true}"#.utf8))
        let intermediate = HubAlert(id:running.id,request:running.request,kind:"done",seq:2)
        guard intermediate.resolve(sample) == nil, event.resolve(sample) != nil else { throw fail }
        sample.pet?.id = running.id
        sample.pet?.request = running.request
        sample.pet?.state = running.status
        pet.receive(sample, alert: false)
        sample.alerts = [event]
        sample.alertSeq = 1
        pet.receive(sample, alert: true)
        guard pet.unread == [done.key], pet.strip.activity == nil,
              let activity = IslandActivity(sample) else { throw fail }
        pet.preferList(done.agent)
        guard pet.filter == 1, pet.listRows.contains(where: { $0.key == done.key }),
              pet.visualState(for: done) == .unread,
              pet.sections(for: pet.listRows).flatMap(\.rows).map(\.key) == [done.key] else { throw fail }
        pet.open(.start)
        pet.prompts[pet.selectedAgent] = "草稿"
        pet.openCompanion(activity)
        guard pet.page == .start, pet.prompt == "草稿" else { throw fail }
        pet.collapse()
        pet.openIsland(activity)
        guard !pet.expanded else { throw fail }
        pet.openCompanion(activity)
        guard pet.page == .detail(running.key), pet.prompt == "草稿" else { throw fail }
        pet.collapse()
        pet.markViewed(done.key)
        guard pet.visualState(for: done) == .done, !pet.needsAttention(done),
              pet.unread.isEmpty else { throw fail }
        probe.receive(demo, alert: false)
        var updates = 0
        probe.layout = { updates += 1 }
        let a = shown.agents[0].agent, b = shown.agents[1].agent
        for _ in 0..<100 {
            probe.previewQuota(a, inside: true)
            probe.previewQuota(a, inside: false)
        }
        probe.settlePreview()
        guard updates == 0, probe.preview == nil else { throw fail }
        probe.previewQuota(a, inside: true)
        probe.settlePreview()
        guard updates == 1, probe.preview?.agent == a else { throw fail }
        for _ in 0..<50 {
            probe.previewQuota(b, inside: true)
            probe.previewQuota(a, inside: false)
            probe.previewQuota(b, inside: false)
            probe.previewQuota(a, inside: true)
        }
        guard updates == 1, probe.preview?.agent == a else { throw fail }
        probe.previewQuota(a, inside: false)
        probe.settlePreview()
        guard updates == 2, probe.preview == nil else { throw fail }
        print("AgentHub macOS island states, progress, exact click targets and stable quota hover passed")
    }
}
