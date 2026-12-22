import Foundation

struct InstalledPet: Codable, Hashable {
    let name: String
    let path: String
    let source: String
}

/// Both native clients use the same directories, validation and package writer.
enum PetPacks {
    private struct Receipt: Decodable {
        let pack: InstalledPet?
        let count: Int?
        let error: String?
    }

    nonisolated private static func read<T: Decodable>(_ result: UnsafeMutablePointer<CChar>?, as: T.Type) throws -> T {
        guard let result else { throw CocoaError(.fileReadUnknown) }
        defer { hub_free(result) }
        return try JSONDecoder().decode(T.self, from: Data(String(cString: result).utf8))
    }

    static func discover() -> [InstalledPet] {
        (try? read(hub_pet_list(), as: [InstalledPet].self)) ?? []
    }

    nonisolated static func transfer(_ url: URL, importing: Bool) throws -> Int {
        guard url.isFileURL else { throw CocoaError(.fileReadUnsupportedScheme) }
        let result = url.withUnsafeFileSystemRepresentation { hub_pet_transfer($0, importing ? 1 : 0) }
        let response = try read(result, as: Receipt.self)
        guard let count = response.count else {
            throw NSError(domain: "AgentHub.Pets", code: 2,
                          userInfo: [NSLocalizedDescriptionKey: response.error ?? "无法传输角色包"])
        }
        return count
    }

    static func create(name: String, data: Data, target: String = "agenthub") throws -> InstalledPet {
        let result = data.withUnsafeBytes { buffer in
            name.withCString { n in
                target.withCString { t in
                    hub_pet_save(n, t, buffer.bindMemory(to: UInt8.self).baseAddress, buffer.count)
                }
            }
        }
        let response = try read(result, as: Receipt.self)
        guard let pack = response.pack else {
            throw NSError(domain: "AgentHub.Pets", code: 1,
                          userInfo: [NSLocalizedDescriptionKey: response.error ?? "无法保存宠物"])
        }
        return pack
    }

    static func builtinSheet() -> Data {
        var bytes = Data(count: 16 * 1024 * 1024)
        let size = bytes.withUnsafeMutableBytes { buffer in
            hub_pet_atlas(buffer.bindMemory(to: UInt8.self).baseAddress, buffer.count)
        }
        bytes.count = size
        return bytes
    }
}
