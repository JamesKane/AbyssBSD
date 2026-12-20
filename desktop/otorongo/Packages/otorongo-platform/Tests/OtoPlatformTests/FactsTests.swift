// SPDX-License-Identifier: BSD-2-Clause
//
// The machine's facts (Facts.swift): what every machine has, and on FreeBSD
// what its sysctls and kernel environment say.

import Testing
@_spi(Otorongo) import OtoPlatform

@Suite struct FactsTests {
    @Test func theRootVolumeIsListedWithASize() throws {
        let root = try #require(Platform.volumes().first { $0.mountPoint == "/" })
        #expect(!root.type.isEmpty && root.totalBytes > 0 && root.availableBytes <= root.totalBytes)
    }

    @Test func theLoopbackHasAnAddress() {
        let addresses = Platform.interfaceAddresses()
        #expect(addresses.contains { $0.address == "127.0.0.1" && $0.kind == .inet && $0.isUp })
    }

    @Test func anUnknownNameIsNil() {
        #expect(Platform.sysctlString("oto.no.such.name") == nil)
        #expect(Platform.sysctlNumber("oto.no.such.name") == nil)
        #expect(Platform.kernelEnvironment("oto.no.such.name") == nil)
    }

    #if os(FreeBSD)
    @Test func freeBSDAnswersBySysctl() throws {
        #expect(Platform.sysctlString("kern.ostype") == "FreeBSD")
        // A longer one, read whole: the kernel's name and the build line after it.
        #expect(Platform.sysctlString("kern.version")?.contains("BSD") == true)
        #expect((Platform.sysctlNumber("hw.ncpu") ?? 0) >= 1)
        #expect((Platform.sysctlNumber("hw.physmem") ?? 0) > 1 << 20, "a 64-bit value")
        let boot = try #require(Platform.bootTime())
        #expect(boot > 1_500_000_000)
    }
    #else
    @Test func linuxSaysNothingBySysctl() {
        #expect(Platform.sysctlString("kern.ostype") == nil && Platform.bootTime() == nil)
    }
    #endif
}
