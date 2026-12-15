import AppKit
import SwiftUI

/// Uses the native text system so that selection, copy, VoiceOver, inertial
/// scrolling and large multiline replies work without one UI object per line.
@MainActor
struct ConversationText: NSViewRepresentable {
    let agent: String
    let rows: [HistoryMessage]
    let jump: Int

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        scroll.hasHorizontalScroller = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.scrollerStyle = .overlay
        scroll.scrollerKnobStyle = .light
        if let text = scroll.documentView as? NSTextView {
            text.isEditable = false
            text.isSelectable = true
            text.isRichText = true
            text.isAutomaticLinkDetectionEnabled = false
            text.drawsBackground = false
            text.focusRingType = .none
            text.textContainerInset = NSSize(width: 6, height: 10)
            text.textContainer?.lineFragmentPadding = 2
            text.textContainer?.widthTracksTextView = true
            text.isHorizontallyResizable = false
            text.isVerticallyResizable = true
            text.autoresizingMask = [.width]
            text.setAccessibilityLabel("聊天记录")
        }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.display(scroll, agent: agent, rows: rows, jump: jump)
    }

    @MainActor final class Coordinator {
        private var previous: [HistoryMessage] = []
        private var starts: [Int] = []
        private var jump: Int?
        private var generation = 0

        private func render(_ entries: [HistoryMessage], agent: String) -> NSAttributedString {
            let result = NSMutableAttributedString(string: "")
            let mine = NSColor(srgbRed: 0.55, green: 0.77, blue: 1, alpha: 1)
            let other = NSColor(srgbRed: 0.31, green: 0.92, blue: 0.70, alpha: 1)
            let copy = NSColor(white: 0.94, alpha: 1)
            let clock = NSColor(white: 0.67, alpha: 1)
            starts = []
            for entry in entries {
                starts.append(result.length)
                let header = NSMutableParagraphStyle()
                header.paragraphSpacing = 5
                header.paragraphSpacingBefore = starts.count == 1 ? 0 : 13
                let label = entry.mine ? "你" : agent
                result.append(NSAttributedString(string: label, attributes: [
                    .font: NSFont.systemFont(ofSize: 12, weight: .semibold),
                    .foregroundColor: entry.mine ? mine : other, .paragraphStyle: header
                ]))
                let stamp = entry.displayTime.map { "    " + $0 } ?? ""
                result.append(NSAttributedString(string: stamp + "\n", attributes: [
                    .font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
                    .foregroundColor: clock, .paragraphStyle: header
                ]))
                let body = NSMutableParagraphStyle()
                body.lineSpacing = 3
                body.paragraphSpacing = 3
                result.append(NSAttributedString(string: entry.text + "\n", attributes: [
                    .font: NSFont.systemFont(ofSize: 14),
                    .foregroundColor: copy, .paragraphStyle: body
                ]))
            }
            return result
        }

        private func y(_ index: Int, _ manager: NSLayoutManager) -> CGFloat {
            guard starts.indices.contains(index) else { return 0 }
            let glyph = manager.glyphIndexForCharacter(at: starts[index])
            return manager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }

        func display(_ scroll: NSScrollView, agent: String, rows: [HistoryMessage], jump: Int) {
            guard self.jump != jump || previous != rows,
                  let text = scroll.documentView as? NSTextView,
                  let manager = text.layoutManager, let container = text.textContainer else { return }
            let viewport = scroll.contentView.bounds
            let atBottom = self.jump != jump || previous.isEmpty || text.bounds.height - viewport.maxY < 16
            self.jump = jump
            var position: (index: Int, delta: CGFloat, selection: NSRange)?
            if !atBottom, !previous.isEmpty {
                // Anchor the visible line, not the absolute y of the document.
                // Older pages can arrive while the user is reading or selecting.
                let top = starts.indices.last { y($0, manager) <= viewport.minY } ?? 0
                let offset = top + max(0, rows.count - previous.count)
                let found = rows.indices.filter { rows[$0] == previous[top] }
                    .min { abs($0 - offset) < abs($1 - offset) }
                if let found {
                    var selected = text.selectedRange()
                    if selected.location != NSNotFound { selected.location -= starts[top] }
                    position = (found, viewport.minY - y(top, manager), selected)
                }
            }
            if previous != rows {
                text.textStorage?.setAttributedString(render(rows, agent: agent))
                previous = rows
            }
            generation += 1
            let expected = generation
            // SwiftUI assigns the initial frame after creating the view.
            DispatchQueue.main.async { [weak self, weak scroll, weak text] in
                guard let self, let scroll, let text, self.generation == expected else { return }
                scroll.layoutSubtreeIfNeeded()
                manager.ensureLayout(for: container)
                let height = max(scroll.contentSize.height, ceil(manager.usedRect(for: container).height)
                                 + 2 * text.textContainerInset.height)
                text.setFrameSize(NSSize(width: scroll.contentSize.width, height: height))
                let bottom = max(0, height - scroll.contentSize.height)
                var target = atBottom ? bottom : viewport.minY
                if let position {
                    target = self.y(position.index, manager) + position.delta
                    let selected = position.selection
                    if selected.location != NSNotFound && selected.length > 0 {
                        let start = self.starts[position.index] + selected.location
                        if start >= 0, start + selected.length <= text.string.utf16.count {
                            text.setSelectedRange(NSRange(location: start, length: selected.length))
                        }
                    }
                }
                scroll.contentView.scroll(to: NSPoint(x: 0, y: min(bottom, max(0, target))))
                scroll.reflectScrolledClipView(scroll.contentView)
            }
        }
    }
}
