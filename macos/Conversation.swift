import AppKit
import SwiftUI

/// Uses the native text system so that selection, copy, VoiceOver, inertial
/// scrolling and large multiline replies work without one UI object per line.
@MainActor
struct ConversationText: NSViewRepresentable {
    let agent: String
    let rows: [HistoryMessage]
    let jump: Int
    var source = false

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
            text.delegate = context.coordinator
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
        context.coordinator.display(scroll, agent: agent, rows: rows, jump: jump, source: source)
    }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate {
        private var previous: [HistoryMessage] = []
        private var starts: [Int] = []
        private var jump: Int?
        private var generation = 0
        private var source = false

        // The standard copy item retains the user's current selection. This
        // additional item always copies the entire original message as text.
        func textView(_ textView: NSTextView, menu: NSMenu, for event: NSEvent,
                      at charIndex: Int) -> NSMenu? {
            guard charIndex != NSNotFound, charIndex < textView.string.utf16.count,
                  let index = starts.indices.last(where: { starts[$0] <= charIndex }),
                  previous.indices.contains(index) else { return menu }
            let copy = NSMenuItem(title: "复制此条 Markdown 原文",
                                  action: #selector(copyMessage(_:)), keyEquivalent: "")
            copy.target = self
            copy.representedObject = previous[index].text
            menu.insertItem(.separator(), at: 0)
            menu.insertItem(copy, at: 0)
            return menu
        }

        @objc private func copyMessage(_ sender: NSMenuItem) {
            guard let raw = sender.representedObject as? String else { return }
            let board = NSPasteboard.general
            board.clearContents()
            if !board.setString(raw, forType: .string) { NSSound.beep() }
        }

        // Runs use UTF-16 offsets supplied by the shared Markdown parser.
        // Links are visual only. No web view, HTML interpretation or requests.
        private func attributes(_ flags: Int) -> [NSAttributedString.Key: Any] {
            let strong = flags & 1 != 0
            let inline = flags & 4 != 0
            let block = flags & 8 != 0
            let heading = flags & 16 != 0
            let link = flags & 32 != 0
            let quote = flags & 64 != 0
            let table = flags & 256 != 0
            let weight: NSFont.Weight = strong || heading ? .semibold : .regular
            let font: NSFont = inline || block ?
                .monospacedSystemFont(ofSize: 12.5, weight: weight) :
                .systemFont(ofSize: heading ? 16 : 14, weight: weight)
            let style = NSMutableParagraphStyle()
            style.lineSpacing = block || table ? 1 : 3
            style.paragraphSpacing = block || table ? 1 : (heading ? 6 : 3)
            if heading { style.paragraphSpacingBefore = 5 }
            if quote || block {
                style.firstLineHeadIndent = 8
                style.headIndent = 8
            }
            if block || table { style.lineBreakMode = .byCharWrapping }
            var result: [NSAttributedString.Key: Any] = [
                .font: font, .paragraphStyle: style,
                .foregroundColor: NSColor(white: quote ? 0.78 : 0.94, alpha: 1)
            ]
            if inline || block {
                result[.backgroundColor] = NSColor(white: 1, alpha: 0.075)
                result[.foregroundColor] = NSColor(srgbRed: 0.76, green: 0.91, blue: 0.99, alpha: 1)
            }
            if flags & 2 != 0 { result[.obliqueness] = 0.16 }
            if flags & 128 != 0 { result[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
            if link {
                result[.underlineStyle] = NSUnderlineStyle.single.rawValue
                result[.foregroundColor] = NSColor(srgbRed: 0.55, green: 0.77, blue: 1, alpha: 1)
            }
            return result
        }

        // Keep the entire transcript in TextKit so selection, VoiceOver,
        // native copy and the source toggle continue to work inside tables.
        private func formatTables(_ tables: [[[[Int]]]], in result: NSMutableAttributedString,
                                  start: Int, count: Int) {
            var limit = count
            for rows in tables.reversed() {
                guard let first = rows.first, !first.isEmpty,
                      rows.allSatisfy({ $0.count == first.count }),
                      rows.count <= 512 / first.count else { continue }
                var end = 0
                var valid = true
                for row in rows {
                    for pair in row {
                        guard pair.count == 2, pair[0] >= end, pair[0] <= pair[1], pair[1] <= limit
                            else { valid = false; break }
                        end = pair[1]
                    }
                    if !valid { break }
                }
                guard valid, end > first[0][0] else { continue }
                let offset = first[0][0]
                let wide = first.count > 4 && rows.count > 1
                let table = NSTextTable()
                table.numberOfColumns = wide ? 2 : first.count
                table.layoutAlgorithm = .fixedLayoutAlgorithm
                table.setContentWidth(100, type: .percentageValueType)
                let output = NSMutableAttributedString(string: "")
                // Very wide comparisons read as one name/value group per record.
                // Bound repeated header text for adversarially long cells.
                let headerUnits = first.reduce(0) { $0 + $1[1] - $1[0] }
                if wide && headerUnits * (rows.count - 1) > 65536 { continue }
                func append(_ pair: [Int], row: Int, column: Int, header: Bool, shaded: Bool) {
                    let cell = NSTextTableBlock(table: table, startingRow: row, rowSpan: 1,
                                                startingColumn: column, columnSpan: 1)
                    let width: CGFloat = wide ? (column == 0 ? 32 : 68) : 100 / CGFloat(first.count)
                    cell.setContentWidth(width, type: .percentageValueType)
                    cell.setWidth(5, type: .absoluteValueType, for: .padding)
                    cell.setWidth(0.5, type: .absoluteValueType, for: .border)
                    cell.setBorderColor(NSColor(white: 1, alpha: 0.10))
                    cell.backgroundColor = NSColor(white: 1, alpha: header ? 0.11 : (shaded ? 0.055 : 0.02))
                    let style = NSMutableParagraphStyle()
                    style.textBlocks = [cell]
                    style.lineSpacing = 2
                    style.lineBreakMode = .byCharWrapping
                    let range = NSRange(location: start + pair[0], length: pair[1] - pair[0])
                    let value = NSMutableAttributedString(attributedString: result.attributedSubstring(from: range))
                    value.append(NSAttributedString(string: "\n", attributes: attributes(0)))
                    let full = NSRange(location: 0, length: value.length)
                    value.addAttribute(.paragraphStyle, value: style, range: full)
                    if header {
                        value.addAttribute(.font, value: NSFont.systemFont(ofSize: 13, weight: .semibold),
                                           range: full)
                    }
                    output.append(value)
                }
                if wide {
                    for (index, fields) in rows.dropFirst().enumerated() {
                        for col in fields.indices {
                            let line = index * first.count + col
                            append(first[col], row: line, column: 0, header: true, shaded: false)
                            append(fields[col], row: line, column: 1, header: false, shaded: index % 2 == 0)
                        }
                    }
                } else {
                    for (index, fields) in rows.enumerated() {
                        for col in fields.indices {
                            append(fields[col], row: index, column: col, header: index == 0, shaded: index % 2 == 0)
                        }
                    }
                }
                // A native block needs its own line terminator. Consume exactly
                // one parser newline, leaving a following paragraph untouched.
                let newline = end < limit && (result.string as NSString).character(at: start + end) == 10
                let range = NSRange(location: start + offset, length: end - offset + (newline ? 1 : 0))
                result.replaceCharacters(in: range, with: output)
                limit = offset
            }
        }

        private func render(_ entries: [HistoryMessage], agent: String) -> NSAttributedString {
            let result = NSMutableAttributedString(string: "")
            let mine = NSColor(srgbRed: 0.55, green: 0.77, blue: 1, alpha: 1)
            let other = NSColor(srgbRed: 0.31, green: 0.92, blue: 0.70, alpha: 1)
            let clock = NSColor(white: 0.67, alpha: 1)
            var byStyle = [0: attributes(0)]
            let literal: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular),
                .foregroundColor: NSColor(white: 0.93, alpha: 1)
            ]
            starts = []
            result.beginEditing()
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
                let markup = source ? nil : entry.md
                let start = result.length
                let display = markup?.text.isEmpty == false ? markup?.text ?? entry.text : entry.text
                result.append(NSAttributedString(string: display + "\n", attributes: source ? literal : byStyle[0]))
                let count = result.length - start - 1
                guard let markup, !markup.text.isEmpty else { continue }
                for run in markup.runs where run.style > 0 && run.start >= 0 &&
                        run.len > 0 && run.start <= count && run.len <= count - run.start {
                    let style = byStyle[run.style] ?? attributes(run.style)
                    byStyle[run.style] = style
                    result.addAttributes(style, range: NSRange(location: start + run.start, length: run.len))
                }
                if let tables = markup.tables, !tables.isEmpty {
                    formatTables(tables, in: result, start: start, count: count)
                }
            }
            result.endEditing()
            return result
        }

        private func y(_ index: Int, _ manager: NSLayoutManager) -> CGFloat {
            guard starts.indices.contains(index) else { return 0 }
            let glyph = manager.glyphIndexForCharacter(at: starts[index])
            return manager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }

        func display(_ scroll: NSScrollView, agent: String, rows: [HistoryMessage], jump: Int,
                     source: Bool = false) {
            let toggled = self.source != source
            guard self.jump != jump || previous != rows || toggled,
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
                    var selected = toggled ? NSRange(location: NSNotFound, length: 0) : text.selectedRange()
                    if selected.location != NSNotFound { selected.location -= starts[top] }
                    position = (found, viewport.minY - y(top, manager), selected)
                }
            }
            if previous != rows || toggled {
                self.source = source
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
