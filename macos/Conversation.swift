import AppKit
import SwiftUI

enum ChatAvatar: String, CaseIterable {
    case hidden = "隐藏", agent = "智能体图标", pet = "桌面宠物"
    static let side: CGFloat = 26
    static let gap: CGFloat = 7

    @MainActor func image(for agent: String, mine: Bool) -> NSImage? {
        switch self {
        case .hidden: return nil
        case .agent:
            return mine ? (PetArtwork.image(0, 0) ?? AppArtwork.otter) : (AppArtwork.provider(agent) ?? AppArtwork.application)
        case .pet:
            return mine ? AppArtwork.application : (PetArtwork.image(0, 0) ?? AppArtwork.otter)
        }
    }
}

/// The same rounded user message in the transcript and short previews.
struct ChatBubble: Shape {
    let mine: Bool
    func path(in rect: CGRect) -> Path {
        RoundedRectangle(cornerRadius: 15, style: .continuous).path(in: rect)
    }
}

// The system appearance can differ from the panel's selected theme.
// Pass explicit colours to TextKit, including literal Markdown and tables.
private extension HubTheme {
    var transcriptInk: NSColor {
        NSColor(ink)
    }
    var transcriptSecondary: NSColor {
        NSColor(secondaryInk)
    }
    var transcriptLink: NSColor {
        NSColor(Color(rgb: scheme == .dark ? 0x529BFF : 0x0063C9))
    }
    var transcriptUser: NSColor {
        NSColor(Color(rgb: scheme == .dark ? 0x28282C : 0xEAEAF0))
    }
}

/// TextKit lays out text only. Include the painted edges and the hover strip
/// in the distance between paragraphs from different turns.
private enum MessageSpacing {
    static let padding: CGFloat = 9
    static let footer: CGFloat = 21
    static let between = padding * 2 + footer
    static let edge: CGFloat = 11
    static let inset = edge + 7
    // Leave 17 pt clear for the expanded overlay scroller on the right.
    static let avatarInset = edge + 17 + ChatAvatar.side + ChatAvatar.gap
}

private struct TranscriptTable {
    static let key = NSAttributedString.Key("AgentHub.Table")
    let fields: [[NSAttributedString]]
    let separateToolbar: Bool
    var range = NSRange(location: NSNotFound, length: 0)

    var tsv: String {
        fields.map { row in
            row.map { field in
                let value = field.string
                if value.contains(where: { $0 == "\t" || $0.isNewline || $0 == "\"" }) {
                    return "\"" + value.replacingOccurrences(of: "\"", with: "\"\"") + "\""
                }
                return value
            }.joined(separator: "\t")
        }.joined(separator: "\n")
    }
}

private enum TranscriptAction: Equatable {
    case fold(Int), copyMessage(Int), copyTable(Int), expandTable(Int)
    var title: String {
        switch self {
        case .fold: return "展开或收起工作过程"
        case .copyMessage: return "复制消息（Markdown 原文）"
        case .copyTable: return "复制表格（TSV）"
        case .expandTable: return "展开表格"
        }
    }
}

private struct WorkHeading: Equatable {
    let index: Int
    let interactive: Bool
    let expanded: Bool
}

@MainActor private final class BubbleLayout: NSLayoutManager {
    var messages: [(Int, Bool)] = []
    var headers = Set<Int>()
    var headings = [Int: WorkHeading]()
    var summaries = Set<Int>()
    var steps = Set<Int>()
    var times = [Int: String]()
    var tables = [TranscriptTable]()
    var pointer: NSPoint?
    var targets: [(NSRect, TranscriptAction)] = []
    var copied: TranscriptAction?
    var userTint = NSColor.windowBackgroundColor
    var ink = NSColor.labelColor
    var hintColor = NSColor.secondaryLabelColor
    var userImage: NSImage?
    var agentImage: NSImage?

    func hit(_ point: NSPoint) -> TranscriptAction? {
        targets.first(where: { $0.0.contains(point) })?.1
    }

    func messageTime(at character: Int) -> String? {
        guard character >= 0, character < (textStorage?.length ?? 0),
              let index = messages.lastIndex(where: { $0.0 <= character }) else { return nil }
        return times[index]
    }

    private func symbol(_ name: String, in rect: NSRect, tint: NSColor, size: CGFloat = 12) {
        let config = NSImage.SymbolConfiguration(pointSize: size, weight: .medium)
            .applying(.init(paletteColors: [tint]))
        guard let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(config) else { return }
        let frame = NSRect(x: rect.midX - image.size.width / 2, y: rect.midY - image.size.height / 2,
                           width: image.size.width, height: image.size.height)
        image.draw(in: frame, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
    }

    private func button(_ action: TranscriptAction, icon: String, in frame: NSRect) {
        targets.append((frame, action))
        let hover = pointer.map { frame.contains($0) } ?? false
        if hover {
            ink.withAlphaComponent(0.08).setFill()
            NSBezierPath(roundedRect: frame, xRadius: 9, yRadius: 9).fill()
        }
        symbol(copied == action ? "checkmark" : icon, in: frame, tint: hover ? ink : hintColor)
    }

    func paintMessages(in dirty: NSRect, at origin: NSPoint) {
        guard let box = textContainers.first, let storage = textStorage else { return }
        let query = dirty.insetBy(dx: -64, dy: -40).offsetBy(dx: -origin.x, dy: -origin.y)
        let visible = glyphRange(forBoundingRect: query, in: box)
        let right = origin.x + box.containerSize.width
        for (i, item) in messages.enumerated() {
            let end = i + 1 < messages.count ? messages[i + 1].0 : storage.length
            guard end > item.0, end <= storage.length else { continue }
            let chars = NSRange(location: item.0, length: max(1, end - item.0 - 1))
            let glyphs = glyphRange(forCharacterRange: chars, actualCharacterRange: nil)
            guard NSIntersectionRange(visible, glyphs).length > 0 else { continue }
            let rect = boundingRect(forGlyphRange: glyphs, in: box).offsetBy(dx: origin.x, dy: origin.y)
            let mine = item.1
            let edge = MessageSpacing.edge
            let x = mine ? min(rect.minX - edge, right + edge - 42) : origin.x
            let frame = NSRect(x: x, y: floor(rect.minY) - MessageSpacing.padding,
                               width: max(1, right + (mine ? edge : 0) - x),
                               height: max(34, ceil(rect.height) + 2 * MessageSpacing.padding))
            if mine, let context = NSGraphicsContext.current?.cgContext {
                context.saveGState()
                context.setFillColor(userTint.cgColor)
                context.addPath(ChatBubble(mine: true).path(in: frame).cgPath)
                context.fillPath()
                context.restoreGState()
            }
            var portrait: NSRect?
            if headers.contains(i), let image = mine ? userImage : agentImage {
                let size = ChatAvatar.side
                let avatar = NSRect(x: mine ? frame.maxX + ChatAvatar.gap : origin.x - edge - ChatAvatar.gap - size,
                                    y: frame.minY + 5, width: size, height: size)
                image.draw(in: avatar, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
                portrait = avatar
            }
            if let heading = headings[i] {
                if heading.interactive {
                    let arrow = NSRect(x: rect.maxX + 2, y: rect.midY - 10, width: 16, height: 20)
                    let hit = rect.union(arrow).insetBy(dx: -3, dy: -2)
                    targets.append((hit, .fold(heading.index)))
                    let hover = pointer.map { hit.contains($0) } ?? false
                    symbol(heading.expanded ? "chevron.down" : "chevron.right",
                           in: arrow, tint: hover ? ink : hintColor, size: 10)
                }
                continue
            }
            if summaries.contains(i) {
                symbol("terminal", in: NSRect(x: origin.x, y: rect.minY, width: 17, height: 17), tint: hintColor)
            }
            guard !steps.contains(i) else { continue }
            let buttonRect = NSRect(x: mine ? frame.maxX - 24 : origin.x - 3, y: frame.maxY - 2,
                                    width: 23, height: MessageSpacing.footer)
            // Only the last answer's copy action persists. Empty space beside
            // a short message must not reveal its timestamp.
            let body = mine ? frame : rect.insetBy(dx: -3, dy: -MessageSpacing.padding)
            let hovered = pointer.map {
                body.contains($0) || portrait?.contains($0) == true || buttonRect.contains($0)
            } ?? false
            guard hovered || (!mine && i == messages.count - 1) else { continue }
            button(.copyMessage(i), icon: "doc.on.doc", in: buttonRect)
            if hovered, let time = times[i] {
                let stamp = time as NSString
                let style: [NSAttributedString.Key: Any] = [
                    .font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
                    .foregroundColor: hintColor
                ]
                let x = mine ? buttonRect.minX - stamp.size(withAttributes: style).width - 4 : buttonRect.maxX + 4
                stamp.draw(at: NSPoint(x: x, y: buttonRect.midY - 7), withAttributes: style)
            }
        }
        guard let p = pointer else { return }
        for (id, table) in tables.enumerated() {
            guard table.range.length > 0, NSMaxRange(table.range) <= storage.length else { continue }
            let glyphs = glyphRange(forCharacterRange: table.range, actualCharacterRange: nil)
            guard NSIntersectionRange(visible, glyphs).length > 0 else { continue }
            let bounds = boundingRect(forGlyphRange: glyphs, in: box).offsetBy(dx: origin.x, dy: origin.y)
            let first = lineFragmentRect(forGlyphAt: glyphs.location, effectiveRange: nil)
            let y = origin.y + first.midY - (table.separateToolbar ? 29 : 0)
            let tools = NSRect(x: right - 63, y: floor(y) - 13, width: 56, height: 26)
            guard p.y >= min(bounds.minY - 8, tools.minY), p.y <= max(bounds.maxY + 8, tools.maxY),
                  p.x >= origin.x - 5, p.x <= right + 5 else { continue }
            ink.withAlphaComponent(0.22).setStroke()
            let outline = NSBezierPath(roundedRect: tools, xRadius: 13, yRadius: 13)
            outline.lineWidth = 0.75
            outline.stroke()
            button(.copyTable(id), icon: "doc.on.doc", in: NSRect(x: tools.minX + 2, y: tools.minY + 2, width: 26, height: 22))
            button(.expandTable(id), icon: "arrow.up.left.and.arrow.down.right",
                   in: NSRect(x: tools.midX, y: tools.minY + 2, width: 26, height: 22))
        }
    }
}

// AppKit owns trackpad gestures. Only smooth discrete wheels and short
// disclosure moves, always relative to the last visible pixel.
@MainActor private final class TranscriptScroll: NSScrollView {
    var enabled=true {didSet {if !enabled {stop()}}}
    private var trajectory:SessionWheel?
    private var movement:Task<Void,Never>?
    private var lastY:CGFloat?
    func stop() {
        movement?.cancel()
        movement=nil
        trajectory=nil
        lastY=nil
    }
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {stop()}
    }
    override func reflectScrolledClipView(_ clip: NSClipView) {
        super.reflectScrolledClipView(clip)
        (documentView as? MessageDocument)?.viewportMoved()
    }
    override func scrollWheel(with event:NSEvent) {
        guard enabled,SessionWheel.advanced,!event.hasPreciseScrollingDeltas,
              event.momentumPhase.isEmpty, event.scrollingDeltaY != 0,
              event.modifierFlags.intersection([.command,.control,.option,.shift]).isEmpty else {
            stop()
            super.scrollWheel(with:event)
            return
        }
        glide(-event.scrollingDeltaY * 28)
    }
    func glide(_ delta:CGFloat) {
        let limit=max(0,contentView.documentRect.height-contentView.bounds.height)
        let now=DispatchTime.now().uptimeNanoseconds
        let from=contentView.bounds.minY
        let ease=SessionWheel(from:from,delta:delta,limit:limit,prior:trajectory,start:now)
        guard from != ease.target else {stop();return}
        trajectory=ease
        lastY=from
        if movement != nil {return}
        let fps=max(60,min(120,window?.screen?.maximumFramesPerSecond ?? 60))
        let interval=UInt64(1_000_000_000/fps)
        movement=Task { @MainActor [weak self] in
            while !Task.isCancelled {
                guard let self,let ease=self.trajectory else {return}
                let clip=self.contentView
                if let y=self.lastY,abs(y-clip.bounds.minY)>1 {self.stop();return}
                let t=DispatchTime.now().uptimeNanoseconds
                var bounds=clip.bounds
                bounds.origin.y=ease.position(at:t)
                clip.scroll(to:clip.constrainBoundsRect(bounds).origin)
                self.reflectScrolledClipView(clip)
                self.lastY=clip.bounds.minY
                if bounds.minY==ease.target {self.stop();return}
                do {try await Task.sleep(nanoseconds:interval)} catch {return}
            }
        }
    }
}

/// The activity is a child of the scrolling document. It never enters
/// NSTextStorage, so Select All, copy, links and Markdown export see only
/// transcript content. Replacing it does not disturb a text selection.
@MainActor final class ConversationActivity: NSView {
    private let icon = NSImageView()
    private let label = NSTextField(wrappingLabelWithString: "")
    override var isFlipped: Bool { true }
    var title: String { label.stringValue }

    override init(frame: NSRect) {
        super.init(frame: frame)
        icon.setAccessibilityElement(false)
        label.setAccessibilityLabel("当前进度")
        label.font = .systemFont(ofSize: 13)
        label.isSelectable = false
        addSubview(icon)
        addSubview(label)
    }
    required init?(coder: NSCoder) { return nil }

    func update(_ activity: String, color: NSColor) {
        let name = activity.contains("网页") ? "magnifyingglass" :
                   activity.contains("命令") ? "terminal" : "ellipsis"
        icon.image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 12, weight: .medium))
        icon.contentTintColor = color
        label.textColor = color
        label.stringValue = activity
    }

    func place(at point: NSPoint, width: CGFloat) {
        let textWidth = max(1, width - 22)
        label.preferredMaxLayoutWidth = textWidth
        let height = max(18, ceil(label.intrinsicContentSize.height))
        frame = NSRect(origin: point, size: NSSize(width: width, height: height))
        icon.frame = NSRect(x: 0, y: 0, width: 17, height: 18)
        label.frame = NSRect(x: 22, y: 0, width: textWidth, height: height)
    }
}

// TextKit clips layout-manager background drawing to its text container.
// Paint the message chrome in the document view, including its avatar gutters.
@MainActor private final class MessageDocument: ChatLinkTextView {
    var activate: ((TranscriptAction) -> Void)?
    private var pointerInWindow: NSPoint?
    private var progress: ConversationActivity?

    func showActivity(_ title: String?, color: NSColor) {
        guard let title else {
            progress?.removeFromSuperview()
            progress = nil
            return
        }
        let line = progress ?? ConversationActivity(frame: .zero)
        if progress == nil {
            addSubview(line)
            progress = line
        }
        line.update(title, color: color)
    }

    func contentHeight(after textHeight: CGFloat, width: CGFloat) -> CGFloat {
        let origin = textContainerOrigin
        let end = origin.y + ceil(textHeight)
        guard let progress else { return end + max(textContainerInset.height, MessageSpacing.padding + MessageSpacing.footer) }
        let y = string.isEmpty ? origin.y : end + MessageSpacing.between
        progress.place(at: NSPoint(x: origin.x, y: y), width: width)
        return progress.frame.maxY + textContainerInset.height
    }

    func viewportMoved() {
        // Clip views can reuse most of the previous viewport while scrolling.
        // Re-evaluate a stationary pointer against the newly visible message.
        if pointerInWindow != nil { setNeedsDisplay(visibleRect) }
    }

    func updateTimeHelp() {
        let selection = selectedRange()
        let stamp = selection.length > 0 || window?.firstResponder === self
            ? (layoutManager as? BubbleLayout)?.messageTime(at: selection.location) : nil
        setAccessibilityHelp(stamp.map { "发送时间 " + $0 })
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        pointerInWindow = nil
        (layoutManager as? BubbleLayout)?.pointer = nil
    }

    override func actionHint(at point: NSPoint) -> String? {
        (layoutManager as? BubbleLayout)?.hit(point)?.title
    }
    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        pointerInWindow = event.locationInWindow
        setNeedsDisplay(visibleRect)
    }
    override func mouseMoved(with event:NSEvent){
        super.mouseMoved(with:event)
        if pointerInWindow != event.locationInWindow {
            pointerInWindow = event.locationInWindow
            setNeedsDisplay(visibleRect)
        }
    }
    override func mouseExited(with event:NSEvent){
        pointerInWindow = nil
        (layoutManager as? BubbleLayout)?.pointer=nil
        setNeedsDisplay(visibleRect)
        super.mouseExited(with:event)
    }
    override func mouseDown(with event:NSEvent){
        (enclosingScrollView as? TranscriptScroll)?.stop()
        if let key = (layoutManager as? BubbleLayout)?.hit(convert(event.locationInWindow, from: nil)) {
            activate?(key)
            return
        }
        super.mouseDown(with:event)
    }
    override func draw(_ dirtyRect:NSRect) {
        if let layout=layoutManager as? BubbleLayout, let container=textContainer {
            layout.ensureLayout(for:container)
            layout.targets.removeAll(keepingCapacity:true)
            layout.pointer = pointerInWindow.map { convert($0, from: nil) }.flatMap { visibleRect.contains($0) ? $0 : nil }
            // A scroll can invalidate only a narrow strip. Keep hit targets
            // for the remainder of the viewport, too.
            layout.paintMessages(in:visibleRect.union(dirtyRect),at:textContainerOrigin)
        }
        super.draw(dirtyRect)
    }
}

@MainActor @discardableResult
func copyTranscript(_ text: String) -> Bool {
    let board = NSPasteboard.general
    board.clearContents()
    guard board.setString(text, forType: .string) else { NSSound.beep(); return false }
    return true
}

/// A snapshot of the original matrix, including columns folded in the chat.
/// It stays readable if the HUD collapses or the session receives more text.
@MainActor private final class TableReader: NSObject, NSWindowDelegate {
    static let shared = TableReader()
    private var panel: NSPanel?

    func show(_ table: TranscriptTable, theme: HubTheme, from view: NSView) {
        let screen = (view.window?.screen ?? NSScreen.main)?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1024, height: 768)
        let rect = NSRect(x: screen.midX - min(470, screen.width * 0.45),
                          y: screen.midY - min(300, screen.height * 0.4),
                          width: min(940, screen.width * 0.9), height: min(600, screen.height * 0.8))
        let reader = panel ?? NSPanel(contentRect: rect, styleMask: [.titled, .closable, .resizable, .nonactivatingPanel],
                                      backing: .buffered, defer: false)
        reader.title = "表格"
        reader.delegate = self
        reader.isReleasedWhenClosed = false
        reader.hidesOnDeactivate = false
        reader.minSize = NSSize(width: 340, height: 210)
        reader.level = view.window?.level ?? .floating
        reader.appearance = NSAppearance(named: theme.scheme == .dark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: ExpandedTable(table: table, theme: theme) { [weak reader] in
            reader?.performClose(nil)
        })
        host.sizingOptions = []
        reader.contentView = host
        panel = reader
        reader.makeKeyAndOrderFront(nil)
    }

    func windowWillClose(_ notification: Notification) {
        panel = nil
    }
}

private struct ExpandedTable: View {
    let table: TranscriptTable
    let theme: HubTheme
    let close: () -> Void
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("\(max(0, table.fields.count - 1)) 行 × \(table.fields.first?.count ?? 0) 列")
                    .foregroundStyle(theme.secondaryInk)
                Spacer()
                Button(copied ? "已复制" : "复制表格（TSV）") {
                    copied = copyTranscript(table.tsv)
                }
                Button("关闭", action: close).keyboardShortcut(.cancelAction)
            }
            Divider()
            ScrollView([.horizontal, .vertical]) {
                Grid(alignment: .topLeading, horizontalSpacing: 24, verticalSpacing: 10) {
                    ForEach(table.fields.indices, id: \.self) { row in
                        if row > 0 { Divider().gridCellUnsizedAxes(.horizontal) }
                        GridRow {
                            ForEach(table.fields[row].indices, id: \.self) { col in
                                let field = table.fields[row][col]
                                if field.containsChatTarget {
                                    ChatLinkCell(value: field, header: row == 0)
                                } else {
                                    Text(verbatim: field.string)
                                        .font(.system(size: 14, weight: row == 0 ? .semibold : .regular))
                                        .frame(minWidth: 72, maxWidth: 320, alignment: .leading)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                    }
                }
                .textSelection(.enabled)
                .foregroundStyle(theme.ink)
                .padding(.trailing, 12)
            }
        }
        .padding(18)
        .background(theme.cardSurface)
        .environment(\.colorScheme, theme.scheme)
    }
}

/// Uses the native text system so that selection, copy, VoiceOver, inertial
/// scrolling and large multiline replies work without one UI object per line.
@MainActor
struct ConversationText: NSViewRepresentable {
    let agent: String
    let avatar: ChatAvatar
    var petRevision: UInt64 = 0
    let viewportSize: CGSize
    let rows: [HistoryMessage]
    let jump: Int
    var duration: String? = nil
    var activity: String? = nil
    var source = false
    var theme: HubTheme = .oled
    var motionAllowed = true

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = TranscriptScroll(frame: NSRect(origin: .zero, size: viewportSize))
        let storage=NSTextStorage()
        context.coordinator.storage=storage
        let layout=BubbleLayout()
        storage.addLayoutManager(layout)
        let inset = avatar == .hidden ? MessageSpacing.inset : MessageSpacing.avatarInset
        let width = max(1, floor(viewportSize.width - inset * 2))
        let box=NSTextContainer(containerSize:NSSize(width:width,height:CGFloat.greatestFiniteMagnitude))
        layout.addTextContainer(box)
        let document=MessageDocument(frame:NSRect(origin:.zero,size:viewportSize),textContainer:box)
        document.activate = { [weak document, weak coordinator=context.coordinator] action in
            if let document { coordinator?.activate(action, in: document) }
        }
        document.maxSize=NSSize(width:CGFloat.greatestFiniteMagnitude,height:CGFloat.greatestFiniteMagnitude)
        scroll.documentView=document
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        scroll.hasHorizontalScroller = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.scrollerStyle = .overlay
        if let text = scroll.documentView as? NSTextView {
            text.isEditable = false
            text.isSelectable = true
            text.isRichText = true
            text.isAutomaticLinkDetectionEnabled = false
            text.delegate = context.coordinator
            text.drawsBackground = false
            text.focusRingType = .none
            text.textContainerInset = NSSize(width: inset, height: 25)
            text.textContainer?.lineFragmentPadding = 2
            text.isHorizontallyResizable = false
            // The coordinator sizes both the text and its trailing activity.
            text.isVerticallyResizable = false
            // The enclosing GeometryReader supplies the actual viewport.
            // Autoresizing a document installed before the host has a size
            // can add the host's growth to the document's initial width.
            text.textContainer?.widthTracksTextView = false
            text.textContainer?.heightTracksTextView = false
            text.autoresizingMask = []
            text.setAccessibilityLabel("聊天记录")
        }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        let c=context.coordinator
        (scroll as? TranscriptScroll)?.enabled=motionAllowed && SessionWheel.advanced
        c.inset = avatar == .hidden ? MessageSpacing.inset : MessageSpacing.avatarInset
        // A collapsed host can briefly propose zero during panel transitions.
        // Keep the current reading position until a real viewport is available.
        guard viewportSize.width > c.inset * 2 + 24, viewportSize.height > 0 else { return }
        c.viewportSize = viewportSize
        let key = "\(agent)-\(avatar.rawValue)-\(petRevision)-\(CompanionSheet.revision)"
        if c.avatarKey != key, let text = scroll.documentView as? NSTextView,
           let layout = text.layoutManager as? BubbleLayout {
            layout.agentImage = avatar.image(for: agent, mine: false)
            layout.userImage = avatar.image(for: agent, mine: true)
            c.avatarKey = key
            text.needsDisplay = true
        }
        c.display(scroll, agent: agent, rows: rows, jump: jump, duration: duration,
                  activity: activity, source: source, theme: theme)
    }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate {
        var storage:NSTextStorage?
        var viewportSize = CGSize.zero
        var inset = MessageSpacing.inset
        private var lastSize = CGSize.zero
        private var contentWidth: CGFloat = 0
        var avatarKey=""
        private var opened = Set<Int>()
        private var focusFold:String?
        private var jumpPending = false
        private var allRows:[HistoryMessage] = []
        private var currentAgent = ""
        private var duration: String?
        private var activity: String?
        private var headings = [Int: WorkHeading]()
        private var summaries = Set<Int>()
        private var steps = Set<Int>()
        private var tables = [TranscriptTable]()
        private var previous: [HistoryMessage] = []
        private var starts: [Int] = []
        private var jump: Int?
        private var generation = 0
        private var layoutPending = false
        private var source = false
        private var theme: HubTheme = .oled

        private func folded(_ rows: [HistoryMessage]) -> [HistoryMessage] {
            headings.removeAll()
            steps.removeAll()
            summaries.removeAll()
            var visible = [HistoryMessage]()
            var i = 0
            while i < rows.count {
                let start = i
                guard rows[i].role == "assistant" else { visible.append(rows[i]); i += 1; continue }
                while i < rows.count && rows[i].role == "assistant" { i += 1 }
                let answer = rows[i - 1]
                let summary = (answer.workSummary ?? "").prefix(256)
                    .split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
                let interactive = i - start > 1 || !summary.isEmpty
                let elapsed: String?
                if let seconds = answer.workSeconds, seconds > 0 {
                    elapsed = Session.formatDuration(seconds)
                } else {
                    // A session measurement belongs only to its completed final turn.
                    elapsed = i == rows.count ? duration : nil
                }
                if interactive || elapsed != nil {
                    let open = interactive && opened.contains(start)
                    headings[visible.count] = WorkHeading(index: start, interactive: interactive, expanded: open)
                    let title = elapsed.map { "用时 " + $0 } ?? "工作过程"
                    visible.append(HistoryMessage(role: "fold-\(start)", text: title, at: 0, md: nil))
                    if open {
                        let first = visible.count
                        visible.append(contentsOf: rows[start..<(i - 1)])
                        if !summary.isEmpty {
                            summaries.insert(visible.count)
                            visible.append(HistoryMessage(role: "summary", text: summary, at: 0, md: nil))
                        }
                        steps.formUnion(first..<visible.count)
                    }
                }
                visible.append(answer)
            }
            return visible
        }

        func textView(_ view: NSTextView, clickedOnLink link: Any, at charIndex: Int) -> Bool {
            guard let label = link as? String,
                  let heading = headings.values.first(where: { $0.interactive && "fold-\($0.index)" == label }),
                  let scroll = view.enclosingScrollView, let jump else { return false }
            if !opened.insert(heading.index).inserted { opened.remove(heading.index) }
            focusFold = label
            display(scroll, agent: currentAgent, rows: allRows, jump: jump, duration: duration,
                    activity: activity, source: source, theme: theme)
            return true
        }

        func originalMessage(at index: Int) -> String? {
            guard previous.indices.contains(index), headings[index] == nil, !summaries.contains(index) else { return nil }
            return previous[index].text
        }

        func tableTSV(at index: Int) -> String? {
            tables.indices.contains(index) ? tables[index].tsv : nil
        }

        fileprivate func activate(_ action: TranscriptAction, in view: NSTextView) {
            let value: String?
            switch action {
            case .fold(let index):
                _ = textView(view, clickedOnLink: "fold-\(index)", at: 0)
                return
            case .copyMessage(let index):
                value = originalMessage(at: index)
            case .copyTable(let index):
                value = tableTSV(at: index)
            case .expandTable(let index):
                if tables.indices.contains(index) { TableReader.shared.show(tables[index], theme: theme, from: view) }
                return
            }
            guard let value, copyTranscript(value), let layout = view.layoutManager as? BubbleLayout else { return }
            layout.copied = action
            view.needsDisplay = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { [weak layout, weak view] in
                guard layout?.copied == action else { return }
                layout?.copied = nil
                view?.needsDisplay = true
            }
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            (notification.object as? MessageDocument)?.updateTimeHelp()
        }

        // The native context menu is also reachable from the keyboard.
        // Preserve selection copy alongside whole-message and table commands.
        func textView(_ textView: NSTextView, menu: NSMenu, for event: NSEvent,
                      at charIndex: Int) -> NSMenu? {
            guard charIndex != NSNotFound, charIndex < textView.string.utf16.count,
                  let index = starts.indices.last(where: { starts[$0] <= charIndex }),
                  let raw = originalMessage(at: index) else { return menu }
            func insert(_ action: TranscriptAction, value: Any) {
                let item = NSMenuItem(title: action.title, action: #selector(transcriptMenu(_:)), keyEquivalent: "")
                item.target = self
                item.representedObject = value
                menu.insertItem(item, at: 0)
            }
            menu.insertItem(.separator(), at: 0)
            insert(.copyMessage(index), value: raw)
            if let id = tables.firstIndex(where: { NSLocationInRange(charIndex, $0.range) }) {
                insert(.expandTable(id), value: tables[id])
                insert(.copyTable(id), value: tables[id].tsv)
            }
            if let stamp = (textView.layoutManager as? BubbleLayout)?.messageTime(at: charIndex) {
                let item = NSMenuItem(title: "发送时间 " + stamp, action: nil, keyEquivalent: "")
                item.isEnabled = false
                menu.insertItem(item, at: 0)
            }
            return menu
        }

        @objc private func transcriptMenu(_ sender: NSMenuItem) {
            if let text = sender.representedObject as? String {
                copyTranscript(text)
            } else if let table = sender.representedObject as? TranscriptTable,
                      let view = storage?.layoutManagers.first?.textContainers.first?.textView {
                TableReader.shared.show(table, theme: theme, from: view)
            }
        }

        // Runs use UTF-16 offsets supplied by the shared Markdown parser.
        // A style bit alone is never a destination.
        private func attributes(_ flags: Int) -> [NSAttributedString.Key: Any] {
            let strong = flags & 1 != 0
            let inline = flags & 4 != 0
            let block = flags & 8 != 0
            let heading = flags & 16 != 0
            let quote = flags & 64 != 0
            let table = flags & 256 != 0
            let weight: NSFont.Weight = strong || heading ? .semibold : .regular
            let font: NSFont
            if inline || block {
                font = .monospacedSystemFont(ofSize: 13, weight: weight)
            } else if table {
                font = .monospacedDigitSystemFont(ofSize: 14, weight: weight)
            } else {
                font = .systemFont(ofSize: heading ? 16 : 14, weight: weight)
            }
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
                .foregroundColor: quote ? theme.transcriptSecondary : theme.transcriptInk
            ]
            if inline || block {
                result[.backgroundColor] = theme.transcriptInk.withAlphaComponent(0.065)
                result[.foregroundColor] = theme.transcriptLink
            }
            if flags & 2 != 0 { result[.obliqueness] = 0.16 }
            if flags & 128 != 0 { result[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
            return result
        }

        // Bounds are checked before this helper. Never split a UTF-16 pair,
        // even when the offsets arrive from an incompatible parser.
        private func boundary(_ offset: Int, in value: NSString) -> Bool {
            offset == value.length || !(0xDC00...0xDFFF).contains(value.character(at: offset))
        }

        // Attach to the original UTF-16 units before TextKit replaces table
        // separators, repeats wide headers or moves subsequent paragraphs.
        private func markLinks(_ links: [HistoryMessage.Markdown.Link], in text: NSString,
                               start: Int, result: NSMutableAttributedString) {
            var end = 0
            for link in links.sorted(by: { $0.start < $1.start }) {
                guard link.start >= end, link.start <= text.length, link.len > 0,
                      link.len <= text.length - link.start,
                      boundary(link.start, in: text), boundary(link.start + link.len, in: text),
                      let destination = ChatDestination(link.target), destination.kind == link.kind else { continue }
                end = link.start + link.len
                result.addAttributes([ChatDestination.key: link.target, .foregroundColor: theme.transcriptLink,
                                      .underlineStyle: NSUnderlineStyle.single.rawValue,
                                      .cursor: NSCursor.pointingHand, .toolTip: link.target],
                                     range: NSRange(location: start + link.start, length: link.len))
            }
        }

        // Keep the entire transcript in TextKit so selection, VoiceOver,
        // native copy and the source toggle continue to work inside tables.
        private func formatTables(_ tables: [[[[Int]]]], in result: NSMutableAttributedString,
                                  start: Int, count: Int) {
            var limit = count
            for rows in tables.reversed() {
                guard let first = rows.first, !first.isEmpty, rows.count <= 512 / first.count,
                      rows.count > 1 || first.count <= 4,
                      rows.allSatisfy({ $0.count == first.count }) else { continue }
                let text = result.string as NSString
                var end = 0
                var valid = true
                for row in rows {
                    for pair in row {
                        guard pair.count == 2, pair[0] >= end, pair[0] <= pair[1], pair[1] <= limit,
                              boundary(start + pair[0], in: text), boundary(start + pair[1], in: text)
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
                let tableWidth = max(1, floor(contentWidth - 6))
                let ownLine = tableWidth / CGFloat(table.numberOfColumns) < 120
                table.setContentWidth(tableWidth, type: .absoluteValueType)
                let output = NSMutableAttributedString(string: "")
                // Very wide comparisons read as one name/value group per record.
                // Bound repeated header text for adversarially long cells.
                let headerUnits = first.reduce(0) { $0 + $1[1] - $1[0] }
                if wide && headerUnits * (rows.count - 1) > 65536 { continue }
                let fields = rows.map { row in
                    row.map { pair in
                        result.attributedSubstring(from: NSRange(location: start + pair[0], length: pair[1] - pair[0]))
                    }
                }
                let rowCount = wide ? (rows.count - 1) * first.count : rows.count
                func append(_ pair: [Int], row: Int, column: Int, header: Bool) {
                    let cell = NSTextTableBlock(table: table, startingRow: row, rowSpan: 1,
                                                startingColumn: column, columnSpan: 1)
                    let fraction: CGFloat = wide ? (column == 0 ? 0.32 : 0.68) : 1 / CGFloat(first.count)
                    let width = max(1, floor(tableWidth * fraction) - 8)
                    cell.setContentWidth(width, type: .absoluteValueType)
                    cell.setWidth(4, type: .absoluteValueType, for: .padding)
                    cell.setWidth(row == 0 && ownLine ? 37 : 9, type: .absoluteValueType, for: .padding, edge: .minY)
                    cell.setWidth(9, type: .absoluteValueType, for: .padding, edge: .maxY)
                    if row < rowCount - 1 && (!wide || (row + 1) % first.count == 0) {
                        cell.setWidth(0.75, type: .absoluteValueType, for: .border, edge: .maxY)
                        cell.setBorderColor(theme.transcriptInk.withAlphaComponent(row == 0 ? 0.28 : 0.13))
                    }
                    let style = NSMutableParagraphStyle()
                    style.textBlocks = [cell]
                    style.alignment = .left
                    if !ownLine && row == 0 && column == table.numberOfColumns - 1 {
                        style.tailIndent = -60
                    }
                    style.lineSpacing = 2
                    style.lineBreakMode = .byCharWrapping
                    let range = NSRange(location: start + pair[0], length: pair[1] - pair[0])
                    let value = NSMutableAttributedString(attributedString: result.attributedSubstring(from: range))
                    value.append(NSAttributedString(string: "\n", attributes: attributes(0)))
                    let full = NSRange(location: 0, length: value.length)
                    value.addAttribute(.paragraphStyle, value: style, range: full)
                    if header {
                        value.addAttribute(.font, value: NSFont.systemFont(ofSize: 13.5, weight: .semibold), range: full)
                    }
                    output.append(value)
                }
                if wide {
                    for (index, fields) in rows.dropFirst().enumerated() {
                        for col in fields.indices {
                            let line = index * first.count + col
                            append(first[col], row: line, column: 0, header: true)
                            append(fields[col], row: line, column: 1, header: false)
                        }
                    }
                } else {
                    for (index, fields) in rows.enumerated() {
                        for col in fields.indices {
                            append(fields[col], row: index, column: col, header: index == 0)
                        }
                    }
                }
                // A native block needs its own line terminator. Consume exactly
                // one parser newline, leaving a following paragraph untouched.
                let newline = end < limit && (result.string as NSString).character(at: start + end) == 10
                let range = NSRange(location: start + offset, length: end - offset + (newline ? 1 : 0))
                output.addAttribute(TranscriptTable.key, value: self.tables.count,
                                    range: NSRange(location: 0, length: output.length))
                self.tables.append(TranscriptTable(fields: fields, separateToolbar: ownLine))
                result.replaceCharacters(in: range, with: output)
                limit = offset
            }
        }

        // Replacing a flat Markdown table with NSTextTableBlock cells changes
        // the UTF-16 offsets. Walk the final paragraphs, preserving each cell's
        // text block but always spacing the message's own terminating paragraph.
        private func spaceMessage(in result: NSMutableAttributedString, from start: Int,
                                  mine: Bool, summary: Bool, spacing: CGFloat) {
            let body = NSMutableParagraphStyle()
            body.alignment = mine ? .right : .left
            body.paragraphSpacing = 4
            body.headIndent = mine ? floor(contentWidth * 0.20) : (summary ? 22 : 0)
            body.firstLineHeadIndent = body.headIndent
            body.lineSpacing = 4

            let string = result.string as NSString
            var cursor = start
            while cursor < result.length {
                let range = string.paragraphRange(for: NSRange(location: cursor, length: 1))
                let end = NSMaxRange(range)
                guard end > cursor else { break }
                let existing = result.attribute(.paragraphStyle, at: cursor, effectiveRange: nil) as? NSParagraphStyle
                cursor = end
                if let existing, !existing.textBlocks.isEmpty { continue }
                let last = end == result.length
                if !source && range.length == 1 && (!last || range.location > start) {
                    // A table already ends with a cell newline. Keep the
                    // message terminator outside the table without a blank row.
                    let gap = NSMutableParagraphStyle()
                    gap.maximumLineHeight = last ? 1 : 5
                    gap.minimumLineHeight = gap.maximumLineHeight
                    gap.paragraphSpacing = last ? spacing : 0
                    result.addAttributes([.paragraphStyle: gap, .font: NSFont.systemFont(ofSize: last ? 1 : 4)],
                                         range: range)
                } else if let existing, existing.paragraphSpacingBefore > 0 {
                    let heading = body.mutableCopy() as! NSMutableParagraphStyle
                    heading.paragraphSpacingBefore = range.location == start ? 0 : 8
                    heading.paragraphSpacing = last ? spacing : 6
                    result.addAttribute(.paragraphStyle, value: heading, range: range)
                } else if last {
                    let tail = body.mutableCopy() as! NSMutableParagraphStyle
                    tail.paragraphSpacing = spacing
                    result.addAttribute(.paragraphStyle, value: tail, range: range)
                } else {
                    result.addAttribute(.paragraphStyle, value: body, range: range)
                }
            }
        }

        private func render(_ entries: [HistoryMessage], agent: String) -> NSAttributedString {
            let result = NSMutableAttributedString(string: "")

            var byStyle = [0: attributes(0)]
            let literal: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular),
                .foregroundColor: theme.transcriptInk
            ]
            starts = []
            tables.removeAll()
            result.beginEditing()
            for (index,entry) in entries.enumerated() {
                starts.append(result.length)
                if let heading = headings[index] {
                    let style = NSMutableParagraphStyle()
                    style.tailIndent = -20
                    style.paragraphSpacing = 13
                    var title: [NSAttributedString.Key: Any] = [
                        .paragraphStyle: style, .font: NSFont.systemFont(ofSize: 13),
                        .foregroundColor: theme.transcriptSecondary
                    ]
                    if heading.interactive { title[.link] = entry.role }
                    result.append(NSAttributedString(string: entry.text, attributes: title))
                    result.append(NSAttributedString(string: "\n", attributes: [.paragraphStyle: style]))
                    continue
                }
                let markup = source ? nil : entry.md
                let start = result.length
                let display = markup?.text.isEmpty == false ? markup?.text ?? entry.text : entry.text
                result.append(NSAttributedString(string: display + "\n", attributes: source ? literal : byStyle[0]))
                if entry.mine && !source && markup == nil && display.contains("**"),
                   let parsed=try? AttributedString(markdown:display,options:.init(interpretedSyntax:.inlineOnlyPreservingWhitespace)) {
                    let plain=String(parsed.characters)
                    result.replaceCharacters(in:NSRange(location:start,length:result.length-start-1),with:plain)
                    var offset=start
                    for run in parsed.runs {
                        let length=String(parsed[run.range].characters).utf16.count
                        if run.inlinePresentationIntent?.contains(.stronglyEmphasized)==true {
                            result.addAttribute(.font,value:NSFont.systemFont(ofSize:14,weight:.semibold),range:NSRange(location:offset,length:length))
                        }
                        offset+=length
                    }
                }
                let count = result.length - start - 1
                let step = steps.contains(index)
                if let markup, !markup.text.isEmpty {
                    let units = markup.text as NSString
                    for run in markup.runs where run.style > 0 && run.start >= 0 &&
                            run.len > 0 && run.start <= count && run.len <= count - run.start &&
                            boundary(run.start, in: units) && boundary(run.start + run.len, in: units) {
                        let style = byStyle[run.style] ?? attributes(run.style)
                        byStyle[run.style] = style
                        result.addAttributes(style, range: NSRange(location: start + run.start, length: run.len))
                    }
                }
                if step && markup?.tables?.isEmpty != false {
                    let stepRange = NSRange(location: start, length: count)
                    let color = summaries.contains(index) ? theme.transcriptSecondary : theme.transcriptInk.withAlphaComponent(0.84)
                    result.addAttribute(.foregroundColor, value: color, range: stepRange)
                    if !source {
                        result.addAttribute(.font, value: NSFont.systemFont(ofSize: 13), range: stepRange)
                    }
                }
                if let markup, !markup.text.isEmpty {
                    if let links = markup.links, !links.isEmpty {
                        markLinks(links, in: markup.text as NSString, start: start, result: result)
                    }
                    if let tables = markup.tables, !tables.isEmpty {
                        formatTables(tables, in: result, start: start, count: count)
                    }
                }
                let spacing: CGFloat
                if index + 1 == entries.count {
                    spacing = 0  // The text view's bottom inset already includes the last footer.
                } else if step {
                    spacing = steps.contains(index + 1) ? 10 : 19
                } else {
                    spacing = MessageSpacing.between
                }
                spaceMessage(in: result, from: start, mine: entry.mine, summary: summaries.contains(index), spacing: spacing)
            }
            result.endEditing()
            // Earlier tables are replaced last. Resolve all offsets only once
            // after every replacement, including the repeated wide-table labels.
            if !tables.isEmpty {
                result.enumerateAttribute(TranscriptTable.key, in: NSRange(location: 0, length: result.length)) { value, range, _ in
                    if let id = value as? Int, self.tables.indices.contains(id) { self.tables[id].range = range }
                }
            }
            return result
        }

        private func y(_ index: Int, _ manager: NSLayoutManager) -> CGFloat {
            guard starts.indices.contains(index), starts[index] < (manager.textStorage?.length ?? 0) else { return 0 }
            let glyph = manager.glyphIndexForCharacter(at: starts[index])
            guard glyph < manager.numberOfGlyphs else { return 0 }
            return manager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }

        private var lastInk: NSColor?
        func display(_ scroll: NSScrollView, agent: String, rows: [HistoryMessage], jump: Int,
                     duration: String? = nil, activity: String? = nil, source: Bool = false, theme: HubTheme = .oled) {
            if self.jump != jump || currentAgent != agent { opened.removeAll() }
            else if rows.count > allRows.count && !allRows.isEmpty && rows.suffix(allRows.count).elementsEqual(allRows) {
                opened = Set(opened.map { $0 + rows.count - allRows.count })
            }
            currentAgent = agent
            allRows = rows
            self.duration = duration
            let oldHeadings = headings
            let rows = folded(allRows)
            // Only the latest, approved activity belongs to this document.
            // Some sources have already echoed the same text as their last reply.
            var nextActivity = source ? nil : activity
            if let last = rows.last, !last.mine, let title = nextActivity,
               (last.md?.text ?? last.text).trimmingCharacters(in: .whitespacesAndNewlines) == title {
                nextActivity = nil
            }
            let activityChanged = self.activity != nextActivity
            let toggled = self.source != source
            let size = viewportSize.width > 0 ? viewportSize : scroll.contentSize
            let width = max(1, floor(size.width - 2 * inset))
            let resized = size != lastSize
            let restyle = width != contentWidth || self.theme != theme || lastInk != theme.transcriptInk
            lastInk = theme.transcriptInk
            let changed = previous != rows || oldHeadings != headings
            let activityOnly = self.jump == jump && !changed && !toggled && !restyle && !resized
            guard !activityOnly || activityChanged,
                  let text = scroll.documentView as? NSTextView,
                  let manager = text.layoutManager, let container = text.textContainer else { return }
            if activityChanged || restyle {
                self.activity = nextActivity
                (text as? MessageDocument)?.showActivity(nextActivity, color: theme.transcriptSecondary)
            }
            // A receipt and the first live event often arrive in one frame.
            // The queued pass measures the updated activity. Retain its jump,
            // reading anchor, disclosure target and selection restoration.
            if activityOnly && layoutPending { return }
            if !activityOnly {
                text.linkTextAttributes = [.foregroundColor:theme.transcriptSecondary,.underlineStyle:0,.cursor:NSCursor.pointingHand]
            }
            let viewport = scroll.contentView.bounds
            let disclosure=focusFold
            focusFold=nil
            if !activityOnly { (scroll as? TranscriptScroll)?.stop() }
            let layoutOnly = (restyle || resized) && !changed && !toggled && self.jump == jump
            // A receipt can update the document again before the deferred
            // layout pass. Keep the user's jump until that pass really runs.
            if self.jump != jump { jumpPending = true }
            let priorHeight = lastSize.height > 0 ? lastSize.height : viewport.height
            let atBottom = jumpPending || previous.isEmpty ||
                text.bounds.height - viewport.minY - priorHeight < (layoutOnly ? 1 : 16)
            lastSize = size
            self.jump = jump
            scroll.scrollerKnobStyle = theme.scheme == .light ? .dark : .light
            // Switching to a narrower layout can rewrap a long reply. Anchor
            // the visible character and its fractional offset within a line.
            var anchor: (character: Int, delta: CGFloat)?
            if layoutOnly, !atBottom, viewport.minY > 0 {
                let point = NSPoint(x: container.lineFragmentPadding + 1,
                                    y: max(0, viewport.minY - text.textContainerOrigin.y + 1))
                let glyph = manager.glyphIndex(for: point, in: container)
                if glyph < manager.numberOfGlyphs {
                    let line = manager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
                    anchor = (manager.characterIndexForGlyph(at: glyph),
                              viewport.minY - text.textContainerOrigin.y - line.minY)
                }
            }
            var position: (index: Int, delta: CGFloat, selection: NSRange)?
            if !layoutOnly, !activityOnly, !atBottom, !previous.isEmpty, starts.count == previous.count {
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
            if changed || toggled || restyle {
                // Styling changes retain all selected UTF-16 ranges, even
                // when pinned to the end of the document. Restore before the
                // deferred layout pass so rapid switches see the same range.
                let saved = layoutOnly ? text.selectedRanges : nil
                contentWidth = width
                if text is MessageDocument {
                    text.textContainerInset = NSSize(width: inset, height: 25)
                    text.setFrameSize(NSSize(width: size.width, height: text.frame.height))
                    container.containerSize = NSSize(width: width, height: CGFloat.greatestFiniteMagnitude)
                }
                self.theme = theme
                self.source = source
                text.textStorage?.setAttributedString(render(rows, agent: agent))
                if let layout=manager as? BubbleLayout {
                    layout.messages=zip(starts,rows).map { ($0.0,$0.1.mine) }
                    layout.targets.removeAll()
                    layout.copied = nil
                    layout.headers.removeAll()
                    layout.times.removeAll()
                    layout.hintColor = theme.transcriptSecondary
                    layout.ink = theme.transcriptInk
                    layout.headings = headings
                    layout.steps = steps
                    layout.summaries = summaries
                    layout.tables = tables
                    layout.userTint = theme.transcriptUser
                    for (i, row) in rows.enumerated() where !steps.contains(i) {
                        if headings[i] != nil || (headings[i - 1] == nil && !steps.contains(i - 1)) {
                            layout.headers.insert(i)
                        }
                        if row.at > 0 { layout.times[i] = row.displayTime }
                    }
                    (text as? MessageDocument)?.updateTimeHelp()
                    text.needsDisplay=true
                }
                if let saved, saved.allSatisfy({ NSMaxRange($0.rangeValue) <= (text.textStorage?.length ?? 0) }) {
                    text.selectedRanges = saved
                }
                previous = rows
            }
            generation += 1
            layoutPending = true
            let expected = generation
            // SwiftUI assigns the initial frame after creating the view.
            DispatchQueue.main.async { [weak self, weak scroll, weak text] in
                guard let self, let scroll, let text, self.generation == expected else { return }
                self.layoutPending = false
                self.jumpPending = false
                scroll.layoutSubtreeIfNeeded()
                manager.ensureLayout(for: container)
                let used = ceil(manager.usedRect(for: container).height)
                let contentHeight = (text as? MessageDocument)?.contentHeight(after: used, width: width)
                    ?? used + 2 * text.textContainerInset.height
                let height = max(size.height, contentHeight)
                let moved = abs(scroll.contentView.bounds.minY - viewport.minY) > 1
                text.setFrameSize(NSSize(width: size.width, height: height))
                // A changing search query must not interrupt a scroll gesture
                // or move a reader who has left the end of the conversation.
                if activityOnly && (!atBottom || moved) { return }
                let bottom = max(0, height - size.height)
                var target = atBottom ? bottom : viewport.minY
                if let anchor, anchor.character < text.string.utf16.count {
                    let glyph = manager.glyphIndexForCharacter(at: anchor.character)
                    let line = manager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
                    target = text.textContainerOrigin.y + line.minY + anchor.delta
                } else if let position {
                    target = self.y(position.index, manager) + position.delta
                    let selected = position.selection
                    if selected.location != NSNotFound && selected.length > 0 {
                        let start = self.starts[position.index] + selected.location
                        if start >= 0, start + selected.length <= text.string.utf16.count {
                            text.setSelectedRange(NSRange(location: start, length: selected.length))
                        }
                    }
                }
                if let disclosure {
                    if let index = rows.firstIndex(where: { $0.role == disclosure }) {
                        let y=self.y(index,manager)+text.textContainerOrigin.y
                        let destination=min(bottom,max(0,y-16))
                        let current=scroll.contentView.bounds.minY
                        // Bring long steps into view without losing the user's place on a short turn.
                        target=min(destination,max(0,atBottom ? bottom : viewport.minY))
                        if let smooth=scroll as? TranscriptScroll,smooth.enabled,abs(target-current)<=SessionWheel.row*3 {
                            smooth.glide(target-current)
                            return
                        }
                    }
                }
                scroll.contentView.scroll(to: NSPoint(x: 0, y: min(bottom, max(0, target))))
                scroll.reflectScrolledClipView(scroll.contentView)
            }
        }
    }
}
