// SPDX-License-Identifier: BSD-2-Clause
//
// Where the Finder's Applications place is (ADR-0008: /usr/local/Applications at the top).

import Testing
@testable import FinderCore

@Suite struct ApplicationsPlaceTests {
    let home = FilePath("/home/kim")!

    private func folder(_ env: [String: String] = [:], existing: Set<String>) -> String {
        Places.applicationsFolder(home: home, environment: env,
                                  exists: { existing.contains($0.description) }).description
    }

    @Test func theFirstExistingSystemEntryOfTheSessionsListWins() {
        let env = ["OTO_APPLICATION_DIRS": "/home/kim/Applications:/opt/Apps:/usr/local/Applications"]
        #expect(folder(env, existing: ["/home/kim/Applications", "/opt/Apps", "/usr/local/Applications"]) == "/opt/Apps")
        #expect(folder(env, existing: ["/home/kim/Applications", "/usr/local/Applications"]) == "/usr/local/Applications")
    }

    @Test func theHomesOwnApplicationsAreNotTheTopLevelOnes() {
        let env = ["OTO_APPLICATION_DIRS": "/home/kim/Applications"]
        #expect(folder(env, existing: ["/home/kim/Applications", "/Applications"]) == "/Applications")
    }

    @Test func withoutTheListItIsUsrLocalThenSlash() {
        #expect(folder(existing: ["/usr/local/Applications", "/Applications"]) == "/usr/local/Applications")
        #expect(folder(existing: ["/Applications"]) == "/Applications")
        #expect(folder(existing: []) == "/usr/local/Applications")
    }

    @Test func relativeEntriesAreIgnoredAndAnExplicitFolderIsKept() {
        #expect(folder(["OTO_APPLICATION_DIRS": "Apps:/x"], existing: ["Apps", "/x"]) == "/x")
        let places = Places(home: home, applications: FilePath("/Applications")!, environment: [:], userName: "Kim")
        #expect(places.applications.description == "/Applications")
    }
}
