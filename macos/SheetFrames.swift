import AppKit

/// Atlas rows keep their published meaning even if a pet omits an action.
/// Build a small occupancy index once, without retaining another bitmap.
struct SheetFrames {
    private let columns: [[Int]]

    init(_ image: CGImage) {
        let side = 96, width = side * 8, height = side * 9
        var rows = Array(repeating: [Int](), count: 9)
        if let canvas = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                  bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) {
            canvas.interpolationQuality = .none
            canvas.setBlendMode(.copy)
            canvas.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            if let pixels = canvas.data?.assumingMemoryBound(to: UInt8.self) {
                for row in 0..<9 {
                    for column in 0..<8 {
                        let start = (row * side * width + column * side) * 4 + 3
                        let occupied = (0..<side).contains { y in
                            let line = start + y * width * 4
                            return (0..<side).contains { pixels[line + $0 * 4] >= 96 }
                        }
                        if occupied { rows[row].append(column) }
                    }
                }
            }
        }
        columns = rows
    }

    var first: Int { columns.firstIndex { !$0.isEmpty } ?? 0 }
    func count(_ row: Int) -> Int { columns.indices.contains(row) ? columns[row].count : 0 }
    func has(_ row: Int) -> Bool { count(row) > 0 }
    func resolve(_ row: Int) -> Int { has(row) ? row : first }

    func crop(_ image: CGImage, _ requested: Int, _ tick: Int) -> CGImage? {
        let row = resolve(requested)
        guard has(row) else { return nil }
        let column = columns[row][max(0, tick) % count(row)]
        let w = image.width / 8, h = image.height / 9
        return image.cropping(to: CGRect(x: column * w, y: row * h, width: w, height: h))
    }

    func tile(_ image: CGImage, _ row: Int, _ tick: Int) -> NSImage? {
        guard let tile = crop(image, row, tick) else { return nil }
        return NSImage(cgImage: tile, size: NSSize(width: tile.width, height: tile.height))
    }

    static func selfTest() -> Bool {
        // A missing idle row, a gap between two frames, and one review frame.
        let width = 128, height = 144
        var bytes = Data(count: width * height * 4)
        for (r, c) in [(1, 2), (1, 7), (8, 3)] {
            let index = ((r * 16 + 8) * width + c * 16 + 8) * 4
            bytes[index + 3] = 255
        }
        guard let provider = CGDataProvider(data: bytes as CFData),
              let image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                                  bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return false }
        let map = SheetFrames(image)
        return map.first == 1 && map.columns[1] == [2, 7] && map.columns[8] == [3]
            && !map.has(0) && map.count(1) == 2 && map.resolve(5) == 1
            && map.crop(image, 0, 2)?.width == 16
    }
}
