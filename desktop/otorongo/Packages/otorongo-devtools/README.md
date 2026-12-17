# otorongo-devtools

See [docs/ARCHITECTURE.md §6.1](../../docs/ARCHITECTURE.md) for what this package is and what it may depend on, and [docs/PHASE1.md](../../docs/PHASE1.md) for its Phase 1 work.

## otorongo-bundle

Makes `Name.app` from a built SwiftPM executable: `Contents/<FreeBSD|Linux>/<exe>` (ADR-0006), the package's
resource bundles (`Pkg_Target.bundle` on FreeBSD, `.resources` on Linux) in `Contents/Resources`, and an
`Info.plist` from an optional template plus flags.

    swift build -c release --product Foo
    otorongo-bundle --build-dir .build/release --product Foo --identifier org.example.Foo \
        --document-type "name=Foo text;ext=foo;role=Editor;uti=org.example.foo;mime=text/x-foo" \
        --icon-file Foo.png --version 1.0 [--link-resources-into DIR] [--platform Linux]

As a SwiftPM command plugin (verified on Linux with Swift 6.3.1; not yet on FreeBSD, so the CLI above is the
supported path there):

    swift package --allow-writing-to-package-directory otorongo-bundle --product Foo --identifier org.example.Foo
