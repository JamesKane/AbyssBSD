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
        #expect(fm.isExecutableFile(atPath: app + "/Contents/\(Bundler.hostPlatform)/Currency Converter"))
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
        #expect(info["OTOArchitectures"] as? [String] == [Bundler.architecture], "the host's, unless told")
        // Foundation reads it back as a bundle.
        let b = try #require(Bundle(path: app))
        #expect(b.bundleIdentifier == "org.otorongo.CurrencyConverter")
    }

    /// The build directory's resource bundles are the application's, except a test target's fixtures.
    @Test func aTestTargetsResourcesAreNotTheApplications() {
        #expect(Bundler.isResourceBundle("otorongo-appearance_Appearance.bundle"))
        #expect(Bundler.isResourceBundle("otorongo-appearance_Appearance.resources"))
        #expect(!Bundler.isResourceBundle("otorongo-apps_SystemProfilerCoreTests.bundle"))
        #expect(!Bundler.isResourceBundle("otorongo-apps_SystemProfilerCoreTests.resources"))
        #expect(!Bundler.isResourceBundle("Appearance.bundle"))
        #expect(!Bundler.isResourceBundle("otorongo-apps_Foo.swiftmodule"))
    }

    /// A cross-built executable, bundled on another host, names its own instruction set.
    @Test func aCrossBuiltExecutableNamesItsArchitecture() throws {
        var spec = BundleSpec(executable: "/nonexistent/Foo", name: "Foo", identifier: "org.example.Foo",
                              outputDirectory: "/nonexistent")
        spec.architecture = "aarch64"
        #expect(try Bundler.infoDictionary(spec)["OTOArchitectures"] as? [String] == ["aarch64"])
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

    private func plist(_ path: String) throws -> [String: Any] {
        let data = try #require(FileManager.default.contents(atPath: path))
        return try #require(try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
    }

    /// A fake SwiftPM build directory: the program and one resource bundle of each spelling.
    private func fakeBuild(in dir: String) throws -> String {
        let build = dir + "/build"
        let fm = FileManager.default
        try fm.createDirectory(atPath: build, withIntermediateDirectories: true)
        let exe = try fakeExecutable(in: build)
        try fm.moveItem(atPath: exe, toPath: build + "/ActivityMonitor")
        for n in ["Pkg_Theme.bundle", "Pkg_Fonts.resources"] {
            try fm.createDirectory(atPath: build + "/" + n, withIntermediateDirectories: true)
            try Data(n.utf8).write(to: URL(fileURLWithPath: build + "/" + n + "/data"))
        }
        try fm.createDirectory(atPath: build + "/Modules", withIntermediateDirectories: true)
        try fm.createDirectory(atPath: build + "/NotResources.bundle", withIntermediateDirectories: true)
        return build
    }

    @Test func platformDirectoryAndExecutableNameFollowTheSpec() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let build = try fakeBuild(in: d)
        var spec = BundleSpec(executable: build + "/ActivityMonitor", name: "Activity Monitor", identifier: "org.example.am",
                              outputDirectory: d)
        spec.executableName = "ActivityMonitor"
        spec.platform = "FreeBSD"
        let app = try Bundler.assemble(spec)
        #expect(app == d + "/Activity Monitor.app")
        #expect(FileManager.default.isExecutableFile(atPath: app + "/Contents/FreeBSD/ActivityMonitor"))
        #expect(!FileManager.default.fileExists(atPath: app + "/Contents/MacOS"))
        let info = try plist(app + "/Contents/Info.plist")
        #expect(info["CFBundleExecutable"] as? String == "ActivityMonitor")
        #expect(info["CFBundleName"] as? String == "Activity Monitor")
    }

    @Test func resourceBundlesAreCopiedOfEitherSpelling() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let build = try fakeBuild(in: d)
        var spec = BundleSpec(executable: build + "/ActivityMonitor", name: "A", identifier: "a", outputDirectory: d)
        spec.resourceBundlesFrom = build
        let app = try Bundler.assemble(spec)
        let r = app + "/Contents/Resources"
        #expect(FileManager.default.contents(atPath: r + "/Pkg_Theme.bundle/data") == Data("Pkg_Theme.bundle".utf8))
        #expect(FileManager.default.contents(atPath: r + "/Pkg_Fonts.resources/data") != nil)
        // A name with no package prefix is not SwiftPM's.
        #expect(!FileManager.default.fileExists(atPath: r + "/NotResources.bundle"))
        #expect((try? FileManager.default.destinationOfSymbolicLink(atPath: r + "/Pkg_Theme.bundle")) == nil)
    }

    /// What bundling against the installed SDK copies: a read-only tree of someone else's (root's) files, with a link. The copy
    /// keeps contents, links and modes (and the owner's write bit, so it can be removed), and asks for no owner.
    @Test func aTreeIsCopiedWithLinksAndModesButNoOwner() throws {
        let d = try scratch()
        defer {
            _ = try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: d + "/from/sub")
            try? FileManager.default.removeItem(atPath: d)
        }
        let from = d + "/from"
        try FileManager.default.createDirectory(atPath: from + "/sub", withIntermediateDirectories: true)
        try Data("one".utf8).write(to: URL(fileURLWithPath: from + "/sub/one"))
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: from + "/sub/one")
        try FileManager.default.createSymbolicLink(atPath: from + "/link", withDestinationPath: "sub/one")
        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: from + "/sub")
        try Bundler.copyTree(from, to: d + "/to")
        #expect(FileManager.default.contents(atPath: d + "/to/sub/one") == Data("one".utf8))
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: d + "/to/link") == "sub/one")
        let mode = try FileManager.default.attributesOfItem(atPath: d + "/to/sub/one")[.posixPermissions] as? NSNumber
        #expect(mode?.intValue == 0o644)
        let dirMode = try FileManager.default.attributesOfItem(atPath: d + "/to/sub")[.posixPermissions] as? NSNumber
        #expect(dirMode?.intValue == 0o755)
    }

    @Test func linkedResourceBundlesShareOneCopyThroughRelativeLinks() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let build = try fakeBuild(in: d)
        let shared = d + "/stage/libexec/otorongo"
        let out = d + "/stage/Applications"
        try FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)
        for name in ["One", "Two"] {
            var spec = BundleSpec(executable: build + "/ActivityMonitor", name: name, identifier: name, outputDirectory: out)
            spec.resourceBundlesFrom = build
            spec.linkResourceBundlesInto = shared
            try Bundler.assemble(spec)
        }
        let link = out + "/Two.app/Contents/Resources/Pkg_Theme.bundle"
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link) == "../../../../libexec/otorongo/Pkg_Theme.bundle")
        // The link resolves to the shared copy, which was made once.
        #expect(FileManager.default.contents(atPath: link + "/data") == Data("Pkg_Theme.bundle".utf8))
        #expect(Bundler.relativePath(from: "/a/b/c", to: "/a/x/y") == "../../x/y")
        #expect(Bundler.relativePath(from: "/a/b", to: "/a/b/c") == "c")
    }

    @Test func documentTypesIconAndTemplateMerge() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let template: [String: Any] = ["CFBundleDocumentTypes": [["CFBundleTypeName": "Old", "CFBundleTypeExtensions": ["old"]]],
                                       "NSServices": [[String: Any]()]]
        let t = d + "/T.plist"
        try PropertyListSerialization.data(fromPropertyList: template, format: .xml, options: 0).write(to: URL(fileURLWithPath: t))
        var spec = BundleSpec(executable: try fakeExecutable(in: d), name: "Viewer", identifier: "org.example.v", outputDirectory: d)
        spec.infoTemplate = t
        spec.iconFile = "Viewer.png"
        spec.documentTypes = [try DocumentType(parsing: "name=PNG image;ext=png, apng;role=Viewer;uti=public.png;mime=image/png")]
        let info = try Bundler.infoDictionary(spec)
        #expect(info["CFBundleIconFile"] as? String == "Viewer.png")
        #expect(info["NSServices"] != nil)
        let types = try #require(info["CFBundleDocumentTypes"] as? [[String: Any]])
        #expect(types.count == 2)
        let png = types[1]
        #expect(png["CFBundleTypeName"] as? String == "PNG image")
        #expect(png["CFBundleTypeExtensions"] as? [String] == ["png", "apng"])
        #expect(png["CFBundleTypeRole"] as? String == "Viewer")
        #expect(png["LSItemContentTypes"] as? [String] == ["public.png"])
        #expect(png["CFBundleTypeMIMETypes"] as? [String] == ["image/png"])
    }

    @Test func documentClassAndServicesComeFromTheirFlags() throws {
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        var spec = BundleSpec(executable: try fakeExecutable(in: d), name: "Tools", identifier: "org.example.t", outputDirectory: d)
        spec.documentTypes = [try DocumentType(parsing: "name=Tally List;ext=tally;role=Editor;class=Tally.TallyDocument")]
        spec.services = [
            try ServiceSpec(parsing: "message=makeUppercase;menu=Tools/Make Uppercase;port=Tools;send=public.utf8-plain-text, public.rtf;return=public.utf8-plain-text;timeout=5000;key=U;data=up"),
            try ServiceSpec(parsing: "message=count;menu=Tools/Count"),
        ]
        let info = try Bundler.infoDictionary(spec)
        let type = try #require((info["CFBundleDocumentTypes"] as? [[String: Any]])?.first)
        #expect(type["NSDocumentClass"] as? String == "Tally.TallyDocument")
        let services = try #require(info["NSServices"] as? [[String: Any]])
        #expect(services.count == 2)
        let up = services[0]
        #expect(up["NSMessage"] as? String == "makeUppercase" && up["NSPortName"] as? String == "Tools")
        #expect((up["NSMenuItem"] as? [String: String])?["default"] == "Tools/Make Uppercase")
        #expect(up["NSSendTypes"] as? [String] == ["public.utf8-plain-text", "public.rtf"])
        #expect(up["NSReturnTypes"] as? [String] == ["public.utf8-plain-text"])
        #expect(up["NSTimeout"] as? Int == 5000 && up["NSUserData"] as? String == "up")
        #expect((up["NSKeyEquivalent"] as? [String: String])?["default"] == "U")
        #expect(services[1]["NSSendTypes"] == nil && services[1]["NSTimeout"] == nil)
        // Beside a template's own services.
        let t = d + "/T.plist"
        try PropertyListSerialization.data(fromPropertyList: ["NSServices": [["NSMessage": "old"]]], format: .xml, options: 0)
            .write(to: URL(fileURLWithPath: t))
        spec.infoTemplate = t
        #expect((try Bundler.infoDictionary(spec)["NSServices"] as? [[String: Any]])?.count == 3)
    }

    @Test func badServicesAreRefused() {
        #expect(throws: BundleError.self) { try ServiceSpec(parsing: "menu=A/B") }
        #expect(throws: BundleError.self) { try ServiceSpec(parsing: "message=m") }
        #expect(throws: BundleError.self) { try ServiceSpec(parsing: "message=m;menu=A;timeout=soon") }
        #expect(throws: BundleError.self) { try ServiceSpec(parsing: "message=m;menu=A;bogus=1") }
        #expect(throws: BundleError.self) { try ServiceSpec(parsing: "message") }
    }

    @Test func badDocumentTypesAndNamesAreRefused() throws {
        #expect(throws: BundleError.self) { try DocumentType(parsing: "ext=png") }
        #expect(throws: BundleError.self) { try DocumentType(parsing: "name=X") }
        #expect(throws: BundleError.self) { try DocumentType(parsing: "name=X;ext=a;role=Boss") }
        #expect(throws: BundleError.self) { try DocumentType(parsing: "name=X;ext=a;bogus=1") }
        let d = try scratch()
        defer { try? FileManager.default.removeItem(atPath: d) }
        var spec = BundleSpec(executable: try fakeExecutable(in: d), name: "X", identifier: "x", outputDirectory: d)
        spec.platform = "../up"
        #expect(throws: BundleError.self) { try Bundler.assemble(spec) }
        spec.platform = "Linux"; spec.iconFile = "a/b.png"
        #expect(throws: BundleError.self) { try Bundler.assemble(spec) }
    }
}
