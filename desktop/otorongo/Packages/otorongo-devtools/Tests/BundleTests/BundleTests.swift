// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
import BundleCore

@Suite struct BundleTests {
    private func scratch() throws -> String {
        let d = NSTemporaryDirectory() + "oto-bundle-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: d, withIntermediateDirectories: true)
        return d
    }

    private func fakeExecutable(in dir: String) throws -> String {
        let p = dir + "/Converter"
        try Data("#!/bin/sh\necho converted\n".utf8).write(to: URL(fileURLWithPath: p))
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: p)
        return p
    }

    @Test func aBundleHasJaguarsLayoutAndInfoPlist() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let res = d + "/Res"
        try FileManager.default.createDirectory(atPath: res + "/English.lproj", withIntermediateDirectories: true)
        try Data("\"Convert\" = \"Convert\";\n".utf8).write(to: URL(fileURLWithPath: res + "/English.lproj/Localizable.strings"))
        var spec = BundleSpec(executable: try fakeExecutable(in: d), name: "Currency Converter",
                              identifier: "org.otorongo.CurrencyConverter", outputDirectory: d)
        spec.resources = res
        spec.version = "1.2"
        let app = try Bundler.assemble(spec)
        #expect(app == d + "/Currency Converter.app")
        let fm = FileManager.default
        #expect(fm.isExecutableFile(atPath: app + "/Contents/MacOS/Currency Converter"))
        #expect(fm.fileExists(atPath: app + "/Contents/Resources/English.lproj/Localizable.strings"))
        #expect(fm.contents(atPath: app + "/Contents/PkgInfo") == Data("APPL????".utf8))
        let data = try #require(fm.contents(atPath: app + "/Contents/Info.plist"))
        let info = try #require(try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
        #expect(info["CFBundleExecutable"] as? String == "Currency Converter")
        #expect(info["CFBundleIdentifier"] as? String == "org.otorongo.CurrencyConverter")
        #expect(info["CFBundleName"] as? String == "Currency Converter")
        #expect(info["CFBundlePackageType"] as? String == "APPL")
        #expect(info["CFBundleShortVersionString"] as? String == "1.2")
        #expect(info["NSPrincipalClass"] as? String == "NSApplication")
        #expect((info["OTOArchitectures"] as? [String])?.count == 1)
        // Foundation reads it back as a bundle.
        let b = try #require(Bundle(path: app))
        #expect(b.bundleIdentifier == "org.otorongo.CurrencyConverter")
    }

    @Test func aTemplateKeepsItsKeysButNotTheBundlesOwn() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let template: [String: Any] = ["NSHumanReadableCopyright": "BSD-2-Clause", "CFBundleIdentifier": "wrong",
                                       "NSPrincipalClass": "MyApplication"]
        let t = d + "/Info.plist"
        try PropertyListSerialization.data(fromPropertyList: template, format: .xml, options: 0)
            .write(to: URL(fileURLWithPath: t))
        var spec = BundleSpec(executable: try fakeExecutable(in: d), name: "App", identifier: "org.example.App",
                              outputDirectory: d)
        spec.infoTemplate = t
        let info = try Bundler.infoDictionary(spec)
        #expect(info["NSHumanReadableCopyright"] as? String == "BSD-2-Clause")
        #expect(info["NSPrincipalClass"] as? String == "MyApplication")
        #expect(info["CFBundleIdentifier"] as? String == "org.example.App")
    }

    @Test func aMissingExecutableIsRefused() throws {
        let spec = BundleSpec(executable: "/nonexistent/x", name: "X", identifier: "x", outputDirectory: NSTemporaryDirectory())
        #expect(throws: BundleError.self) { try Bundler.assemble(spec) }
    }
}
