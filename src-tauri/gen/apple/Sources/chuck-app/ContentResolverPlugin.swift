import UIKit
import Tauri

class ResolveArgs: Decodable {
    let uri: String
}

class ContentResolverPlugin: Plugin {
    @objc public func resolveContentUri(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ResolveArgs.self)
        let url = URL(string: args.uri)!
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        let tempURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("chuck_archive_\(Date().timeIntervalSince1970).zip")
        try FileManager.default.copyItem(at: url, to: tempURL)
        invoke.resolve(["path": tempURL.path])
    }
}

@_cdecl("init_plugin_content_resolver")
func initPlugin() -> Plugin {
    return ContentResolverPlugin()
}
