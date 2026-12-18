// SPDX-License-Identifier: BSD-2-Clause
//
// `swift package otorongo-bundle --product Foo --identifier org.example.Foo ...`
// builds the product in release and makes Foo.app from it with the `otorongo-bundle` tool (PHASE7 S2).
// Every flag the tool takes is passed through (`--document-type`, `--icon-file`, `--version`, `--output`...);
// `--build-dir` and `--executable` are the plugin's own business.

import PackagePlugin
import Foundation

@main
struct OtorongoBundlePlugin: CommandPlugin {
    func performCommand(context: PluginContext, arguments: [String]) async throws {
        var extractor = ArgumentExtractor(arguments)
        let products = extractor.extractOption(named: "product")
        guard let product = products.first, products.count == 1 else {
            throw PluginError("give exactly one --product NAME (an executable product of this package)")
        }
        let debug = extractor.extractFlag(named: "debug") > 0
        let result = try packageManager.build(.product(product),
                                              parameters: .init(configuration: debug ? .debug : .release, logging: .concise))
        guard result.succeeded else { throw PluginError("building \(product) failed:\n\(result.logText)") }
        guard let built = result.builtArtifacts.first(where: { $0.kind == .executable && $0.url.lastPathComponent == product }) else {
            throw PluginError("\(product) is not an executable product")
        }
        let tool = try context.tool(named: "otorongo-bundle")
        var forwarded = ["--executable", built.url.path, "--build-dir", built.url.deletingLastPathComponent().path,
                         "--name", product]
        // The rest are the tool's own flags; ours were taken out above. A given --name wins (it comes last).
        forwarded += extractor.remainingArguments
        if !forwarded.contains("--output") { forwarded += ["--output", context.package.directoryURL.path] }
        let process = Process()
        process.executableURL = tool.url
        process.arguments = forwarded
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw PluginError("otorongo-bundle exited with \(process.terminationStatus)") }
    }
}

struct PluginError: Error, CustomStringConvertible {
    let description: String
    init(_ d: String) { description = d }
}
