// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
@_spi(Otorongo) @testable import AppKit
@testable import FileChooserCore

struct ArgumentTests {
    @Test func theLineThePortalMakesIsUnderstood() {
        let a = ChooserArguments.parse(["save", "--title", "Save it", "--name", "a.txt", "--folder", "/tmp",
                                        "--filter", "Text\u{1}*.txt\u{1}*.md"])
        #expect(a?.kind == .save && a?.title == "Save it" && a?.name == "a.txt" && a?.folder == "/tmp")
        #expect(a?.filters == [["*.txt", "*.md"]] && a?.fileTypes == ["txt", "md"])
    }

    @Test func nonsenseIsRefused() {
        #expect(ChooserArguments.parse([]) == nil)
        #expect(ChooserArguments.parse(["delete"]) == nil)
        #expect(ChooserArguments.parse(["open", "--title"]) == nil)
        #expect(ChooserArguments.parse(["open", "--frobnicate"]) == nil)
    }

    @Test func aPatternThatIsNotAnExtensionLetsEverythingThrough() {
        var a = ChooserArguments(); a.filters = [["*.txt"], ["README*"]]
        #expect(a.fileTypes == nil)
        a.filters = []
        #expect(a.fileTypes == nil)
    }

    @Test func theAnswerIsNULTerminatedBytes() {
        #expect(chooserAnswer(.OK, paths: ["/a", "/b"]) == Array("ok".utf8) + [0] + Array("/a".utf8) + [0] + Array("/b".utf8) + [0])
        #expect(chooserAnswer(.cancel, paths: ["/a"]) == Array("cancel".utf8) + [0])
        #expect(chooserAnswer(.OK, paths: []) == Array("cancel".utf8) + [0])
    }
}

@MainActor
struct PanelTests {
    @Test func theOpenPanelTakesTheOptions() {
        _ = OffscreenBackendProvider()
        var a = ChooserArguments(); a.kind = .open; a.multiple = true; a.title = "Pick"; a.accept = "Choose"
        a.filters = [["*.txt"]]
        guard let p = makeChooserPanel(a) as? NSOpenPanel else { Issue.record("not an open panel"); return }
        #expect(p.allowsMultipleSelection && p.message == "Pick" && p.prompt == "Choose" && p.allowedFileTypes == ["txt"])
        #expect(p.canChooseFiles && !p.canChooseDirectories)
    }

    @Test func aFolderRequestChoosesFolders() {
        _ = OffscreenBackendProvider()
        var a = ChooserArguments(); a.directory = true
        let p = makeChooserPanel(a) as? NSOpenPanel
        #expect(p?.canChooseDirectories == true && p?.canChooseFiles == false)
    }

    @Test func theSavePanelStartsWithTheName() {
        _ = OffscreenBackendProvider()
        var a = ChooserArguments(); a.kind = .save; a.name = "Letter.rtf"; a.folder = "/tmp"
        let p = makeChooserPanel(a)
        #expect(!(p is NSOpenPanel) && p.nameFieldStringValue == "Letter.rtf" && p.directoryURL?.path == "/tmp")
    }
}
