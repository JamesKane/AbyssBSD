// SPDX-License-Identifier: BSD-2-Clause
//
// defaults(1): the domains in a folder of the test's own.

import Testing
import Foundation
import DefaultsCore

@Suite struct DefaultsTests {
    private func folder() throws -> String {
        let d = NSTemporaryDirectory() + "oto-defaults-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: d, withIntermediateDirectories: true)
        return d
    }

    private func tool(_ d: String, stdin: Data = Data()) -> DefaultsTool {
        DefaultsTool(store: DefaultsStore(directory: d + "/.config"), standardInput: { stdin })
    }

    private func read(_ d: String, _ domain: String) throws -> [String: Any] {
        let data = try #require(FileManager.default.contents(atPath: d + "/.config/\(domain).plist"))
        return try DefaultsStore.parse(data)
    }

    private func said(_ o: DefaultsTool.Output) -> String { String(decoding: o.data, as: UTF8.self) }

    @Test func domainsLiveInXDGConfigHomeOrDotConfig() throws {
        #expect(try DefaultsStore(environment: ["HOME": "/home/kim"]).directory == "/home/kim/.config")
        #expect(try DefaultsStore(environment: ["HOME": "/home/kim", "XDG_CONFIG_HOME": "/x/cfg"]).directory == "/x/cfg")
        #expect(try DefaultsStore(environment: ["HOME": "/home/kim", "XDG_CONFIG_HOME": "rel"]).directory == "/home/kim/.config")
        #expect(throws: DefaultsError.self) { try DefaultsStore(environment: [:]) }
    }

    @Test func writingMakesTypedValuesAndReadingPrintsThem() throws {
        let d = try folder()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let t = tool(d)
        for args in [["write", "org.example.app", "name", "Jim Midnite"], ["write", "org.example.app", "size", "-int", "12"],
                     ["write", "org.example.app", "ratio", "-float", "1.5"], ["write", "org.example.app", "on", "-bool", "yes"],
                     ["write", "org.example.app", "blob", "-data", "01 02 ff"], ["write", "org.example.app", "n", "-5"],
                     ["write", "org.example.app", "list", "-array", "a", "b c"],
                     ["write", "org.example.app", "opts", "-dict", "k", "v", "z", "1"]] {
            let r = t.run(args)
            #expect(r.status == 0, "\(args): \(r.message)")
        }
        let plist = try read(d, "org.example.app")
        #expect(plist["name"] as? String == "Jim Midnite" && plist["n"] as? String == "-5")
        #expect((plist["size"] as? NSNumber)?.intValue == 12 && (plist["ratio"] as? NSNumber)?.doubleValue == 1.5)
        #expect(plist["on"] as? Bool == true && plist["blob"] as? Data == Data([1, 2, 255]))
        #expect(plist["list"] as? [String] == ["a", "b c"] && plist["opts"] as? [String: String] == ["k": "v", "z": "1"])
        #expect(said(t.run(["read", "org.example.app", "name"])) == "\"Jim Midnite\"\n")
        #expect(said(t.run(["read", "org.example.app", "on"])) == "1\n")
        #expect(said(t.run(["read", "org.example.app", "blob"])) == "<0102ff>\n")
        #expect(said(t.run(["read", "org.example.app", "list"])) == "(\n    a,\n    \"b c\"\n)\n")
        for (key, type) in [("name", "string"), ("size", "integer"), ("ratio", "float"), ("on", "boolean"), ("blob", "data"),
                            ("list", "array"), ("opts", "dictionary")] {
            #expect(said(t.run(["read-type", "org.example.app", key])) == "Type is \(type)\n", "\(key)")
        }
        #expect(said(t.run(["read", "org.example.app"])).hasPrefix("{\n    blob = <0102ff>;\n"))
    }

    @Test func missingThingsFailWithAStatusAndAMessage() throws {
        let d = try folder()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let t = tool(d)
        var r = t.run(["read", "org.nobody"])
        #expect(r.status == 1 && r.message == "Domain org.nobody does not exist")
        _ = t.run(["write", "org.example.app", "a", "1"])
        r = t.run(["read", "org.example.app", "b"])
        #expect(r.status == 1 && r.message.contains("(org.example.app, b) does not exist"))
        #expect(t.run(["frobnicate"]).status == 1)
        #expect(t.run([]).status == 1)
        #expect(t.run(["write", "org.example.app", "k", "-int", "twelve"]).status == 1)
        #expect(t.run(["write", "org.example.app", "k", "-bool", "maybe"]).status == 1)
        #expect(t.run(["write", "org.example.app", "k", "-data", "abc"]).status == 1)
        // A name with a slash is a path to a property list.
        #expect(t.run(["write", d + "/by-path", "k", "v"]).status == 0 && FileManager.default.fileExists(atPath: d + "/by-path.plist"))
        #expect(t.run(["write", ".hidden", "k", "v"]).status == 1)
        #expect(t.run(["write", "", "k", "v"]).status == 1)
    }

    @Test func deleteRemovesAKeyOrTheDomainAndDomainsListsTheFiles() throws {
        let d = try folder()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let t = tool(d)
        _ = t.run(["write", "org.b", "x", "1"]); _ = t.run(["write", "org.b", "y", "2"]); _ = t.run(["write", "org.a", "x", "1"])
        #expect(said(t.run(["domains"])) == "org.a, org.b\n")
        #expect(t.run(["delete", "org.b", "x"]).status == 0)
        #expect(try read(d, "org.b").keys.sorted() == ["y"])
        #expect(t.run(["delete", "org.b", "x"]).status == 1)
        #expect(t.run(["delete", "org.b"]).status == 0)
        #expect(said(t.run(["domains"])) == "org.a\n" && t.run(["delete", "org.b"]).status == 1)
    }

    @Test func arraysAndDictionariesGrowAndSpellTheirNotation() throws {
        let d = try folder()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let t = tool(d)
        _ = t.run(["write", "o", "l", "-array-add", "a"]); _ = t.run(["write", "o", "l", "-array-add", "b", "c"])
        _ = t.run(["write", "o", "m", "-dict-add", "k", "1"]); _ = t.run(["write", "o", "m", "-dict-add", "j", "2"])
        _ = t.run(["write", "o", "spelt", "(one, \"two words\", { a = b; })"])
        let plist = try read(d, "o")
        #expect(plist["l"] as? [String] == ["a", "b", "c"] && plist["m"] as? [String: String] == ["k": "1", "j": "2"])
        let spelt = try #require(plist["spelt"] as? [Any])
        #expect(spelt.count == 3 && spelt[1] as? String == "two words" && (spelt[2] as? [String: String]) == ["a": "b"])
        #expect(t.run(["write", "o", "str", "-array-add", "x"]).status == 0)   // a new key is a new array
        _ = t.run(["write", "o", "name", "text"])
        #expect(t.run(["write", "o", "name", "-array-add", "x"]).status == 1)
        #expect(t.run(["write", "o", "bad", "(a, b"]).status == 1)
        #expect(t.run(["write", "o", "bad", "{ a b }"]).status == 1)
    }

    @Test func exportWritesXMLAndImportReadsXMLOrBinaryBytes() throws {
        let d = try folder()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let t = tool(d)
        _ = t.run(["write", "org.example.app", "name", "h\u{e9} \u{1F406}"])
        let exported = t.run(["export", "org.example.app", "-"])
        #expect(exported.data.starts(with: Array("<?xml".utf8)))
        let file = d + "/out.plist"
        #expect(t.run(["export", "org.example.app", file]).status == 0)
        #expect(FileManager.default.contents(atPath: file) == exported.data)
        // Binary in, through standard input; the stored file keeps the format it had (XML here).
        let binary = try PropertyListSerialization.data(fromPropertyList: ["k": "v", "n": 3], format: .binary, options: 0)
        let r = tool(d, stdin: binary).run(["import", "org.imported", "-"])
        #expect(r.status == 0)
        #expect(try read(d, "org.imported")["k"] as? String == "v")
        #expect(tool(d, stdin: Data([0xFF, 0xFE, 0x00])).run(["import", "org.bad", "-"]).status == 1)
        #expect(tool(d, stdin: Data("<plist version=\"1.0\"><array/></plist>".utf8)).run(["import", "org.bad", "-"]).status == 1)
        #expect(!FileManager.default.fileExists(atPath: d + "/.config/org.bad.plist"))
    }

    @Test func aBinaryDomainStaysBinaryAndATornFileIsRefused() throws {
        let d = try folder()
        defer { try? FileManager.default.removeItem(atPath: d) }
        let t = tool(d)
        try FileManager.default.createDirectory(atPath: d + "/.config", withIntermediateDirectories: true)
        let binary = try PropertyListSerialization.data(fromPropertyList: ["a": 1], format: .binary, options: 0)
        try binary.write(to: URL(fileURLWithPath: d + "/.config/org.bin.plist"))
        #expect(t.run(["write", "org.bin", "b", "-int", "2"]).status == 0)
        let after = try #require(FileManager.default.contents(atPath: d + "/.config/org.bin.plist"))
        #expect(after.starts(with: Array("bplist".utf8)) && t.run(["read-type", "org.bin", "b"]).status == 0)
        try Data("<plist><dict><key>a".utf8).write(to: URL(fileURLWithPath: d + "/.config/org.torn.plist"))
        #expect(t.run(["read", "org.torn"]).status == 1)
        #expect(t.run(["write", "org.torn", "k", "v"]).status == 1)
        // No temporary file is left beside the domains.
        #expect(try FileManager.default.contentsOfDirectory(atPath: d + "/.config").allSatisfy { !$0.hasSuffix(".tmp") })
    }

    @Test func notationQuotesWhatIsNotBareAndParsesWhatItPrints() throws {
        #expect(Notation.text("plain/word-1.2") == "plain/word-1.2" && Notation.text("a b") == "\"a b\"")
        #expect(Notation.text("say \"hi\"\n") == "\"say \\\"hi\\\"\\n\"" && Notation.text("") == "\"\"")
        let nested: [String: Any] = ["k": ["a", ["b": "c d"]] as [Any], "e": [Any]()]
        let printed = Notation.text(nested)
        let back = try #require(try Notation.parse(printed) as? [String: Any])
        #expect(back["e"] as? [Any] != nil && (back["k"] as? [Any])?.count == 2)
        #expect(try Notation.parse("just text") == nil)
    }
}
