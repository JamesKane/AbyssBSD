// SPDX-License-Identifier: BSD-2-Clause
//
// Desktop entries, which are untrusted files that say what to run (PHASE4
// S3.2).

import Testing
@testable import LaunchServicesCore

private func entry(_ body: String) -> DesktopEntry? {
    DesktopEntry(bytes: [UInt8](("[Desktop Entry]\nType=Application\nName=Draw\n" + body).utf8))
}

/// The arguments for an `Exec` line as written in the file.
private func run(_ exec: String, files: [String] = [], icon: String = "") -> [String]? {
    let all = launches(exec, files: files, icon: icon)
    #expect(all.map { $0.count == 1 } ?? true, "one launch")
    return all?.first
}

private func launches(_ exec: String, files: [String] = [], icon: String = "") -> [[String]]? {
    entry("Exec=\(exec)\n\(icon.isEmpty ? "" : "Icon=\(icon)\n")")?.launches(files: files, location: "/a/draw.desktop")
}

@Suite struct DesktopEntryFileTests {
    @Test func theEntryGroupIsReadAndOthersAreNot() throws {
        let text = """
        # a comment\r
        [Desktop Entry]\r
        Type = Application\r
        Name=Draw\\sIt
        Name[fr]=Dessin
        Exec=draw %U
        MimeType=image/png;image/a\\;b;
        NoDisplay=false
        Terminal=true
        X-Other=ignored
        [Desktop Action new]
        Name=Not this one
        Exec=draw --new
        """
        let e = try #require(DesktopEntry(bytes: [UInt8](text.utf8)))
        #expect(e.type == "Application" && e.name == "Draw It" && e.exec == "draw %U")
        #expect(e.mimeTypes == ["image/png", "image/a;b"] && e.needsTerminal && !e.noDisplay)
        #expect(e.skipReason() == "needs a terminal" && e.skipReason(haveTerminal: true) == nil)
    }

    @Test func whatIsNotAnEntryIsRefused() {
        for text in ["", "Name=x\n[Desktop Entry]\n", "[Other]\n[Desktop Entry]\n", "[Desktop Entry]\nName=a\nName=b\n",
                     "[Desktop Entry]\n[Desktop Entry]\n", "[Desktop Entry]\nName=a\0b\n"] {
            #expect(DesktopEntry(bytes: [UInt8](text.utf8)) == nil, "\(text.debugDescription)")
        }
        var bad = [UInt8]("[Desktop Entry]\nName=".utf8)
        bad.append(contentsOf: [0xFF, 0xFE])
        #expect(DesktopEntry(bytes: bad) == nil, "not UTF-8")
        #expect(DesktopEntry(bytes: [UInt8](repeating: 0x20, count: DesktopEntry.maxBytes + 1)) == nil)
    }

    @Test func anEntrysIDIsItsPathWithDashes() {
        #expect(DesktopEntry.fileID(relativePath: "foo/bar.desktop") == "foo-bar.desktop")
    }

    @Test func whatAPersonShouldNotSeeIsSkipped() throws {
        let hidden = try #require(entry("Exec=x\nNoDisplay=true\n"))
        let elsewhere = try #require(entry("Exec=x\nOnlyShowIn=GNOME;KDE;\n"))
        let ours = try #require(entry("Exec=x\nOnlyShowIn=Otorongo;\n"))
        #expect(hidden.skipReason() != nil && elsewhere.skipReason() != nil && ours.skipReason() == nil)
        #expect(try #require(entry("")).skipReason() == "no Exec")
    }
}

@Suite struct DesktopExecTests {
    /// With no shell, what a shell would act on is only ever text.
    @Test func shellSyntaxIsNothingButText() {
        #expect(run("draw ; rm -rf ~ | sh > x & *") == ["draw", ";", "rm", "-rf", "~", "|", "sh", ">", "x", "&", "*"])
        #expect(run("draw $(reboot) `id`") == ["draw", "$(reboot)", "`id`"])
        // In quotes the specification wants them escaped; bare, it's refused.
        #expect(run(#"draw "$(reboot)""#) == nil)
        #expect(run(#"draw "`id`""#) == nil)
    }

    /// Two layers: the value's escapes, then the argument's quoting.
    @Test func quotingIsUndoneAfterTheValuesEscapes() {
        #expect(run(#""/opt/My App/draw" "two words" """#) == ["/opt/My App/draw", "two words", ""])
        #expect(run(#"draw "a\\\\b""#) == ["draw", #"a\b"#], "four backslashes make one")
        #expect(run(#"draw "\\$HOME \\"q\\"""#) == ["draw", #"$HOME "q""#])
        #expect(run(#"draw a\sb"#) == ["draw", "a", "b"], "a value's \\s is a space before the splitting")
        for broken in [#"draw "open"#, #"draw "a"b"#, #"draw a"b""#, #"draw "a\\q""#] {
            #expect(run(broken) == nil, "\(broken)")
        }
    }

    @Test func fileCodesTakeTheFilesAsWholeArguments() {
        let files = ["/tmp/a b.png", "http://example.com/c;d.png"]
        #expect(run("draw %U --end", files: files) == ["draw"] + files + ["--end"])
        #expect(run("draw %F", files: ["/tmp/a b.png", "/c"]) == ["draw", "/tmp/a b.png", "/c"])
        // One file at a time: a launch for each.
        #expect(launches("draw %f", files: ["/a", "/b"]) == [["draw", "/a"], ["draw", "/b"]])
        #expect(run("draw --open=%u", files: ["/a"]) == ["draw", "--open=/a"])
        // With no file the code goes, and an argument that was only it.
        #expect(run("draw %f %F %%") == nil, "two file codes")
        #expect(run("draw %f %%") == ["draw", "%"])
        #expect(run("draw --open=%u") == ["draw", "--open="])
        #expect(run("draw", files: ["/a"]) == ["draw"], "no file code")
        // What a name holds is never read again as a code or split.
        #expect(run("draw %f", files: ["/tmp/%F $x"]) == ["draw", "/tmp/%F $x"])
    }

    /// `%f` and `%F` take file names: a `file:` URL is made one.
    @Test func fileNameCodesTakeLocalFilesOnly() {
        for url in ["file:///tmp/a%20b", "file://localhost/tmp/a%20b", "FILE:/tmp/a%20b"] {
            #expect(run("draw %F", files: [url]) == ["draw", "/tmp/a b"], "\(url)")
            #expect(run("draw %f", files: [url]) == ["draw", "/tmp/a b"], "\(url)")
            #expect(run("draw %U", files: [url]) == ["draw", url], "as given")
        }
        for url in ["http://example.com/x", "file://elsewhere/x", "file:x", "file:///a%00b", "file:///a%2", "file:///a%zz",
                    "file:///a%FF", "file:///a?b", "file://localhost"] {
            #expect(run("draw %f", files: [url]) == nil, "\(url)")
            #expect(run("draw %F", files: [url]) == nil, "\(url)")
        }
        #expect(launches("draw %f", files: ["/a", "http://x/y"]) == nil, "none is started")
    }

    /// A name that could be read as an option is not passed.
    @Test func onlyPathsAndURLsAreOpened() {
        for name in ["-rf", "--help", "relative/path", "", ":x", "1ab:x"] {
            #expect(run("draw %u", files: [name]) == nil, "\(name)")
        }
        #expect(run("draw %u", files: ["http://example.com/x"]) != nil)
    }

    @Test func theOtherCodesAsTheSpecificationHasThem() {
        #expect(run("draw %c %k", icon: "brush") == ["draw", "Draw", "/a/draw.desktop"])
        #expect(run("draw %i", icon: "brush") == ["draw", "--icon", "brush"])
        #expect(run("draw %i") == ["draw"])
        #expect(run("draw %d %D %n %N %v %m x") == ["draw", "x"], "deprecated ones go")
        for invalid in ["draw %x", "draw %", "draw --files=%F", "draw a%i", #"draw "%f""#, "%f", "%c", "a=b draw", ""] {
            #expect(run(invalid) == nil, "\(invalid)")
        }
        #expect(run(#"draw "100%%""#) == ["draw", "100%"])
    }
}
