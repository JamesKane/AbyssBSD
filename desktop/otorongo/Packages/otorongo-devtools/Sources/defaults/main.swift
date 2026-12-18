// SPDX-License-Identifier: BSD-2-Clause
//
// defaults(1): read and write the preference domains in ~/.config (see DefaultsTool and docs/man/defaults.1).

import Foundation
import DefaultsCore

do {
    let tool = DefaultsTool(store: try DefaultsStore(environment: ProcessInfo.processInfo.environment))
    let result = tool.run(Array(CommandLine.arguments.dropFirst()))
    FileHandle.standardOutput.write(result.data)
    if !result.message.isEmpty { FileHandle.standardError.write(Data((result.message + "\n").utf8)) }
    exit(result.status)
} catch {
    FileHandle.standardError.write(Data("defaults: \(error)\n".utf8))
    exit(1)
}
