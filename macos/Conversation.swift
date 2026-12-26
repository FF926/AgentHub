import AppKit
import SwiftUI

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
        NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 1) // #38BDF8
    }
}

/// TextKit lays out text only. Include the painted edges and the hover strip
/// in the distance between paragraphs from different turns.
private enum MessageSpacing {
    static let padding: CGFloat = 8
    static let footer: CGFloat = 17
    static let between = padding * 2 + footer
    static let avatar: CGFloat = 30
    static let avatarGap: CGFloat = 7
    static let edge: CGFloat = 10
    static let avatarInset = edge + avatar + avatarGap + 9
}

@MainActor private final class BubbleLayout: NSLayoutManager {
    var messages:[(Int,Bool)] = []
    var headers=Set<Int>()
    var footer=[Int:(String?,String?)]()
    var pointer:NSPoint?
    var targets:[(NSRect,String)]=[]
    var steps=Set<Int>()
    var userTint=NSColor.controlAccentColor
    private func arrow(_ center:NSPoint, expanded:Bool) {
        let path=NSBezierPath()
        path.lineCapStyle = .round
        path.lineJoinStyle = .round
        path.lineWidth=1.4
        let offsets:[(CGFloat,CGFloat)]=expanded ? [(-3,-1.5),(0,1.5),(3,-1.5)] : [(-1.5,-3),(1.5,0),(-1.5,3)]
        for (i,offset) in offsets.enumerated() {
            let point=NSPoint(x:center.x+offset.0,y:center.y+offset.1)
            if i==0 {path.move(to:point)} else {path.line(to:point)}
        }
        hintColor.setStroke()
        path.stroke()
    }
    func hit(_ point:NSPoint)->String? { targets.first(where:{$0.0.contains(point)})?.1 }
    var hintColor=NSColor.secondaryLabelColor
    var pet:NSImage?
    var logo:NSImage?
    var light=false
    func paintMessages(in dirty:NSRect, at origin:NSPoint) {
        if let box=textContainers.first, let storage=textStorage {
            let query = dirty.insetBy(dx:-64,dy:-40).offsetBy(dx:-origin.x,dy:-origin.y)
            let visible = glyphRange(forBoundingRect:query,in:box)
            for (i,item) in messages.enumerated() {
                let end=i+1<messages.count ? messages[i+1].0 : storage.length
                guard end>item.0, item.0 < storage.length, end<=storage.length else {continue}
                let link=storage.attribute(.link,at:item.0,effectiveRange:nil) as? String
                let glyphs=glyphRange(forCharacterRange:NSRange(location:item.0,length:max(1,end-item.0-1)),actualCharacterRange:nil)
                guard glyphs.length > 0, NSIntersectionRange(visible,glyphs).length>0 else {continue}
                let rect=boundingRect(forGlyphRange:glyphs,in:box).offsetBy(dx:origin.x,dy:origin.y)
                guard rect.insetBy(dx:-50,dy:-18).intersects(dirty) else {continue}
                if let link, link.hasPrefix("fold-") {
                    let hit=NSRect(x:origin.x-10,y:rect.midY-10,width:56,height:20)
                    targets.append((hit,link))
                    if let pointer,hit.contains(pointer) {
                        hintColor.withAlphaComponent(0.09).setFill()
                        NSBezierPath(roundedRect:hit,xRadius:6,yRadius:6).fill()
                    }
                    arrow(NSPoint(x:origin.x+1,y:rect.midY),expanded:true)
                    continue
                }
                if steps.contains(i) {
                    let rail=NSRect(x:origin.x,y:rect.minY-2,width:1.5,height:rect.height+4)
                    hintColor.withAlphaComponent(0.26).setFill()
                    NSBezierPath(roundedRect:rail,xRadius:0.75,yRadius:0.75).fill()
                    continue
                }
                let mine=item.1
                let image=mine ? pet : (headers.contains(i) ? logo : nil)
                let limit=box.containerSize.width
                let contentWidth=min(limit,ceil(rect.width))
                let w=max(46,contentWidth+24)
                let edge=mine ? origin.x+limit+MessageSpacing.edge : origin.x-MessageSpacing.edge
                let bubble=NSRect(x:mine ? edge-w : edge,y:floor(rect.minY)-MessageSpacing.padding,
                                  width:w,height:max(34,ceil(rect.height)+2*MessageSpacing.padding))
                let path = NSBezierPath(roundedRect: bubble, xRadius: 14, yRadius: 14)
                let fill: NSColor = mine
                    ? NSColor(srgbRed: 0.051, green: 0.106, blue: 0.165, alpha: 1) // #0D1B2A
                    : NSColor(srgbRed: 0.047, green: 0.051, blue: 0.075, alpha: 1) // #0C0D13
                let stroke: NSColor = mine
                    ? NSColor(srgbRed: 0.114, green: 0.263, blue: 0.400, alpha: 1) // #1D4366
                    : NSColor(srgbRed: 0.114, green: 0.125, blue: 0.169, alpha: 1) // #1D202B
                fill.setFill()
                path.fill()
                stroke.setStroke()
                path.lineWidth = 1.0
                path.stroke()
                // Use the existing gap. Moving across the label never relays out the text.
                if let p=pointer, let (key,time)=footer[i], p.y>=bubble.minY && p.y<bubble.maxY+MessageSpacing.footer {
                    let y=bubble.maxY+1
                    let attrs:[NSAttributedString.Key:Any]=[.font:NSFont.systemFont(ofSize:10.5,weight:.medium),.foregroundColor:hintColor]
                    var x=bubble.minX+6
                    if let key {
                        let hit=NSRect(x:bubble.minX,y:y,width:51,height:16)
                        targets.append((hit,key))
                        if hit.contains(p) {
                            hintColor.withAlphaComponent(0.09).setFill()
                            NSBezierPath(roundedRect:hit,xRadius:5,yRadius:5).fill()
                        }
                        arrow(NSPoint(x:x+5,y:y+8),expanded:false)
                        ("过程" as NSString).draw(at:NSPoint(x:x+14,y:y+1),withAttributes:attrs)
                        x=hit.maxX+6
                    }
                    if let time {
                        let stamp=time as NSString
                        let font=NSFont.monospacedDigitSystemFont(ofSize:10,weight:.regular)
                        let style:[NSAttributedString.Key:Any]=[.font:font,.foregroundColor:hintColor.withAlphaComponent(0.56)]
                        stamp.draw(at:NSPoint(x:mine ? bubble.maxX-stamp.size(withAttributes:style).width-5 : x,y:y+2),withAttributes:style)
                    }
                }
                if let image {
                    let size = MessageSpacing.avatar
                    let gap = MessageSpacing.avatarGap
                    let avatar=NSRect(x:mine ? bubble.maxX+gap : bubble.minX-gap-size,
                                      y:bubble.minY+1,width:size,height:size)
                    let inset:CGFloat=1
                    image.draw(in:avatar.insetBy(dx:inset,dy:inset),from:.zero,operation:.sourceOver,
                               fraction:1,respectFlipped:true,hints:nil)
                }
            }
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

// TextKit clips layout-manager background drawing to its text container.
// Paint the message chrome in the document view, including its avatar gutters.
@MainActor private final class MessageDocument: NSTextView {
    private var tracking:NSTrackingArea?
    var toggle:((String)->Void)?
    override func updateTrackingAreas(){
        super.updateTrackingAreas()
        if let tracking {removeTrackingArea(tracking)}
        let area=NSTrackingArea(rect:.zero,options:[.activeAlways,.inVisibleRect,.mouseMoved,.mouseEnteredAndExited],owner:self,userInfo:nil)
        tracking=area
        addTrackingArea(area)
    }
    override func mouseMoved(with event:NSEvent){
        super.mouseMoved(with:event)
        if let layout=layoutManager as? BubbleLayout {
            let p=convert(event.locationInWindow,from:nil)
            if layout.hit(p) != nil {NSCursor.pointingHand.set()}
            if layout.pointer?.y != p.y || layout.pointer.flatMap({layout.hit($0)}) != layout.hit(p) {layout.pointer=p;setNeedsDisplay(visibleRect)}
        }
    }
    override func mouseExited(with event:NSEvent){
        (layoutManager as? BubbleLayout)?.pointer=nil
        setNeedsDisplay(visibleRect)
        super.mouseExited(with:event)
    }
    override func mouseDown(with event:NSEvent){
        (enclosingScrollView as? TranscriptScroll)?.stop()
        if let key=(layoutManager as? BubbleLayout)?.hit(convert(event.locationInWindow,from:nil)) {toggle?(key);return}
        super.mouseDown(with:event)
    }
    override func draw(_ dirtyRect:NSRect) {
        if let layout=layoutManager as? BubbleLayout, let container=textContainer {
            layout.ensureLayout(for:container)
            layout.targets.removeAll(keepingCapacity:true)
            if layout.pointer != nil, let window {
                layout.pointer=convert(window.mouseLocationOutsideOfEventStream,from:nil)
            }
            // A scroll can invalidate only a narrow strip. Keep hit targets
            // for the remainder of the viewport, too.
            layout.paintMessages(in:visibleRect.union(dirtyRect),at:textContainerOrigin)
        }
        super.draw(dirtyRect)
    }
}

/// Uses the native text system so that selection, copy, VoiceOver, inertial
/// scrolling and large multiline replies work without one UI object per line.
@MainActor
struct ConversationText: NSViewRepresentable {
    let agent: String
    @AppStorage("chatAvatars") private var avatars = true
    @AppStorage("chatPetAvatar") private var petAvatar = false
    var petRevision: UInt64 = 0
    let rows: [HistoryMessage]
    let jump: Int
    var source = false
    var theme: HubTheme = .oled
    var motionAllowed = true

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = TranscriptScroll()
        let storage=NSTextStorage()
        context.coordinator.storage=storage
        let layout=BubbleLayout()
        storage.addLayoutManager(layout)
        let box=NSTextContainer(containerSize:NSSize(width:420,height:CGFloat.greatestFiniteMagnitude))
        layout.addTextContainer(box)
        let document=MessageDocument(frame:NSRect(x:0,y:0,width:420,height:100),textContainer:box)
        document.toggle={ [weak document,weak coordinator=context.coordinator] key in
            if let document { _=coordinator?.textView(document,clickedOnLink:key,at:0) }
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
            text.textContainerInset = NSSize(width: 15, height: 14)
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
        let c=context.coordinator
        (scroll as? TranscriptScroll)?.enabled=motionAllowed && SessionWheel.advanced
        if c.avatars != avatars || c.avatarKey != "\(agent)-\(petAvatar)-\(petRevision)-\(CompanionSheet.revision)-\(theme.rawValue)" {
            (scroll.documentView as? NSTextView)?.textContainerInset=NSSize(width:avatars ? MessageSpacing.avatarInset : 16,height:26)
            c.avatars=avatars
            c.avatarKey="\(agent)-\(petAvatar)-\(petRevision)-\(CompanionSheet.revision)-\(theme.rawValue)"
            c.needsStyle=true
            if let layout=(scroll.documentView as? NSTextView)?.layoutManager as? BubbleLayout {
                let provider = AppArtwork.provider(agent) ?? AppArtwork.application
                let pet = PetArtwork.image(0, 0)
                layout.logo = avatars ? (petAvatar ? pet : provider) : nil
                layout.pet = avatars ? (petAvatar ? AppArtwork.application : pet) : nil
            }
        }
        context.coordinator.display(scroll, agent: agent, rows: rows, jump: jump, source: source, theme: theme)
    }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate {
        var storage:NSTextStorage?
        var avatars=false, needsStyle=false
        var avatarKey=""
        private var opened = Set<Int>()
        private var focusFold:String?
        private var jumpPending = false
        private var allRows:[HistoryMessage] = []
        private var currentAgent = ""
        private var collapsed=[Int:String]()
        private var steps=Set<Int>()
        private func folded(_ rows:[HistoryMessage]) -> [HistoryMessage] {
            collapsed.removeAll()
            steps.removeAll()
            var visible:[HistoryMessage] = []
            var i = 0
            while i < rows.count {
                let start = i
                if rows[i].role != "assistant" { visible.append(rows[i]); i += 1; continue }
                while i < rows.count && rows[i].role == "assistant" { i += 1 }
                if i-start > 1 {
                    let open = opened.contains(start)
                    let title = "过程"
                    if open {visible.append(HistoryMessage(role:"fold-\(start)",text:title,at:0,md:nil))}
                    else {collapsed[visible.count]="fold-\(start)"}
                    if open {
                        let first=visible.count
                        visible.append(contentsOf:rows[start..<(i-1)])
                        steps.formUnion(first..<visible.count)
                    }
                }
                visible.append(rows[i-1])
            }
            return visible
        }
        func textView(_ view:NSTextView, clickedOnLink link:Any, at charIndex:Int) -> Bool {
            guard let label = link as? String, label.hasPrefix("fold-"),
                  let index = Int(label.dropFirst(5)), let scroll = view.enclosingScrollView,
                  let jump else { return false }
            if !opened.insert(index).inserted { opened.remove(index) }
            focusFold=label
            display(scroll,agent:currentAgent,rows:allRows,jump:jump,source:source,theme:theme)
            return true
        }
        private var previous: [HistoryMessage] = []
        private var starts: [Int] = []
        private var jump: Int?
        private var generation = 0
        private var source = false
        private var theme: HubTheme = .oled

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
            let font: NSFont
            if inline || block {
                font = .monospacedSystemFont(ofSize: 13, weight: weight)
            } else if table {
                font = .monospacedDigitSystemFont(ofSize: 14, weight: weight)
            } else {
                font = .systemFont(ofSize: heading ? 18 : 14, weight: weight)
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
            if link {
                result[.underlineStyle] = NSUnderlineStyle.single.rawValue
                result[.foregroundColor] = theme.transcriptLink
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
                // Align the entire column, including its heading, when all
                // populated values begin with a number (units may follow).
                let numeric = first.indices.map { column -> Bool in
                    guard !wide, rows.count > 1 else { return false }
                    var populated = false
                    for fields in rows.dropFirst() {
                        let pair = fields[column]
                        guard pair[1] > pair[0] else { continue }
                        let range = NSRange(location: start + pair[0], length: pair[1] - pair[0])
                        let raw = (result.string as NSString).substring(with: range)
                        let body = raw.drop(while: { $0.isWhitespace || "+-−".contains($0) })
                        guard body.first?.isNumber == true else { return false }
                        populated = true
                    }
                    return populated
                }
                func append(_ pair: [Int], row: Int, column: Int, header: Bool) {
                    let cell = NSTextTableBlock(table: table, startingRow: row, rowSpan: 1,
                                                startingColumn: column, columnSpan: 1)
                    let width: CGFloat = wide ? (column == 0 ? 32 : 68) : 100 / CGFloat(first.count)
                    cell.setContentWidth(width, type: .percentageValueType)
                    cell.setWidth(4, type: .absoluteValueType, for: .padding)
                    cell.setWidth(8, type: .absoluteValueType, for: .padding, edge: .minY)
                    cell.setWidth(8, type: .absoluteValueType, for: .padding, edge: .maxY)
                    if !wide || (row + 1) % first.count == 0 {
                        cell.setWidth(0.5, type: .absoluteValueType, for: .border, edge: .maxY)
                        cell.setBorderColor(theme.transcriptInk.withAlphaComponent(0.2))
                    }
                    let style = NSMutableParagraphStyle()
                    style.textBlocks = [cell]
                    if numeric[column] {
                        style.alignment = .right
                        if column + 1 < first.count && !numeric[column + 1] {
                            // Adjacent right/left aligned content needs a real gutter.
                            cell.setWidth(first.count <= 3 ? 20 : 11, type: .absoluteValueType,
                                          for: .padding, edge: .maxX)
                        }
                    }
                    style.lineSpacing = 2
                    style.lineBreakMode = .byCharWrapping
                    let range = NSRange(location: start + pair[0], length: pair[1] - pair[0])
                    let value = NSMutableAttributedString(attributedString: result.attributedSubstring(from: range))
                    value.append(NSAttributedString(string: "\n", attributes: attributes(0)))
                    let full = NSRange(location: 0, length: value.length)
                    value.addAttribute(.paragraphStyle, value: style, range: full)
                    if header {
                        value.addAttributes([.font: NSFont.systemFont(ofSize: 13, weight: .medium),
                                             .foregroundColor: theme.transcriptSecondary], range: full)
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
                result.replaceCharacters(in: range, with: output)
                limit = offset
            }
        }

        // Replacing a flat Markdown table with NSTextTableBlock cells changes
        // the UTF-16 offsets. Walk the final paragraphs, preserving each cell's
        // text block but always spacing the message's own terminating paragraph.
        private func spaceMessage(in result: NSMutableAttributedString, from start: Int,
                                  mine: Bool, step: Bool, spacing: CGFloat) {
            let body = NSMutableParagraphStyle()
            body.alignment = mine ? .right : .left
            body.paragraphSpacing = 2
            body.headIndent = mine ? 40 : (step ? 12 : 0)
            body.firstLineHeadIndent = body.headIndent
            body.tailIndent = mine ? 0 : -22
            body.lineSpacing = 3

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
            result.beginEditing()
            for (index,entry) in entries.enumerated() {
                starts.append(result.length)
                if entry.role.hasPrefix("fold-") {
                    let foldStyle=NSMutableParagraphStyle()
                    foldStyle.firstLineHeadIndent=12
                    foldStyle.headIndent=12
                    foldStyle.paragraphSpacing=8
                    result.append(NSAttributedString(string:entry.text,attributes:[
                        .paragraphStyle:foldStyle,
                        .link:entry.role, .font:NSFont.systemFont(ofSize:10.5,weight:.medium),
                        .foregroundColor:theme.transcriptSecondary]))
                    result.append(NSAttributedString(string:"\n",attributes:[.paragraphStyle:foldStyle]))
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
                if let markup, !markup.text.isEmpty {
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
                let step = steps.contains(index)
                if step && markup?.tables?.isEmpty != false {
                    let stepRange = NSRange(location: start, length: count)
                    result.addAttribute(.foregroundColor, value: theme.transcriptInk.withAlphaComponent(0.67), range: stepRange)
                    if !source {
                        result.addAttribute(.font, value: NSFont.systemFont(ofSize: 12.5), range: stepRange)
                    }
                }
                let spacing: CGFloat
                if index + 1 == entries.count {
                    spacing = 0  // The text view's bottom inset already includes the last footer.
                } else if step {
                    spacing = steps.contains(index + 1) ? 10 : 19
                } else {
                    spacing = entries[index + 1].role.hasPrefix("fold-") ? 27 : MessageSpacing.between
                }
                spaceMessage(in: result, from: start, mine: entry.mine, step: step, spacing: spacing)
            }
            result.endEditing()
            return result
        }

        private func y(_ index: Int, _ manager: NSLayoutManager) -> CGFloat {
            guard starts.indices.contains(index) else { return 0 }
            let glyph = manager.glyphIndexForCharacter(at: starts[index])
            return manager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }

        private var lastInk: NSColor?
        func display(_ scroll: NSScrollView, agent: String, rows: [HistoryMessage], jump: Int,
                     source: Bool = false, theme: HubTheme = .oled) {
            if self.jump != jump || currentAgent != agent { opened.removeAll() }
            else if rows.count > allRows.count && !allRows.isEmpty && rows.suffix(allRows.count).elementsEqual(allRows) {
                opened = Set(opened.map { $0 + rows.count - allRows.count })
            }
            currentAgent = agent
            allRows = rows
            let oldCollapsed=collapsed
            let rows = folded(allRows)
            let toggled = self.source != source
            let restyle = needsStyle || self.theme != theme || lastInk != theme.transcriptInk
            needsStyle=false
            lastInk = theme.transcriptInk
            let changed = previous != rows || oldCollapsed != collapsed
            guard self.jump != jump || changed || toggled || restyle,
                  let text = scroll.documentView as? NSTextView,
                  let manager = text.layoutManager, let container = text.textContainer else { return }
            text.linkTextAttributes = [.foregroundColor:theme.transcriptSecondary,.underlineStyle:0,.cursor:NSCursor.pointingHand]
            let viewport = scroll.contentView.bounds
            let disclosure=focusFold
            focusFold=nil
            (scroll as? TranscriptScroll)?.stop()
            let themeOnly = restyle && !changed && !toggled && self.jump == jump
            // A receipt can update the document again before the deferred
            // layout pass. Keep the user's jump until that pass really runs.
            if self.jump != jump { jumpPending = true }
            let atBottom = jumpPending || previous.isEmpty ||
                text.bounds.height - viewport.maxY < (themeOnly ? 1 : 16)
            self.jump = jump
            scroll.scrollerKnobStyle = theme.scheme == .light ? .dark : .light
            // Switching to a narrower layout can rewrap a long reply. Anchor
            // the visible character and its fractional offset within a line.
            var anchor: (character: Int, delta: CGFloat)?
            if themeOnly, !atBottom, viewport.minY > 0 {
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
            if !themeOnly, !atBottom, !previous.isEmpty {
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
                let saved = themeOnly ? text.selectedRanges : nil
                self.theme = theme
                self.source = source
                text.textStorage?.setAttributedString(render(rows, agent: agent))
                if let layout=manager as? BubbleLayout {
                    layout.messages=zip(starts,rows).map { ($0.0,$0.1.mine) }
                    layout.headers.removeAll()
                    layout.footer.removeAll()
                    layout.hintColor=theme.transcriptSecondary
                    layout.steps=steps
                    layout.userTint=NSColor(theme.controlTint)
                    for (i,row) in rows.enumerated() where !row.role.hasPrefix("fold-") {
                        if !steps.contains(i) {layout.headers.insert(i)}
                        layout.footer[i]=(collapsed[i],row.at>0 ? row.displayTime : nil)
                    }
                    layout.light=theme.scheme == .light
                    text.needsDisplay=true
                }
                if let saved { text.selectedRanges = saved }
                previous = rows
            }
            generation += 1
            let expected = generation
            // SwiftUI assigns the initial frame after creating the view.
            DispatchQueue.main.async { [weak self, weak scroll, weak text] in
                guard let self, let scroll, let text, self.generation == expected else { return }
                self.jumpPending = false
                scroll.layoutSubtreeIfNeeded()
                if text.frame.width != scroll.contentSize.width {
                    text.setFrameSize(NSSize(width: scroll.contentSize.width, height: text.frame.height))
                }
                manager.ensureLayout(for: container)
                let height = max(scroll.contentSize.height, ceil(manager.usedRect(for: container).height)
                                 + 2 * text.textContainerInset.height)
                text.setFrameSize(NSSize(width: scroll.contentSize.width, height: height))
                let bottom = max(0, height - scroll.contentSize.height)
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
                    let header=rows.firstIndex(where:{$0.role==disclosure})
                    if let index=header ?? self.collapsed.first(where:{$0.value==disclosure})?.key {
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
