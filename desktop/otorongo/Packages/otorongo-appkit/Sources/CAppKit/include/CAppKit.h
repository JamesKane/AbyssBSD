/* SPDX-License-Identifier: BSD-2-Clause
 *
 * AppKit's enumerations and option sets, in C (ADR-0003, Phase 0
 * amendment): `@objcMembers` silently drops members whose types are Swift
 * option sets, so every enum or option set that crosses AppKit's API is
 * declared here, in the form Swift's importer turns into an enum or an
 * `OptionSet`. The values are those Apple documents for each constant;
 * AppKit's Swift gives each the modern SDK's nested name
 * (`NSEvent.EventType`, `NSWindow.StyleMask`, ...).
 */
#ifndef OTO_CAPPKIT_H
#define OTO_CAPPKIT_H

#define OTO_ENUM(_type, _name) \
    enum __attribute__((enum_extensibility(open))) _name : _type; \
    typedef enum _name _name; \
    enum __attribute__((enum_extensibility(open))) _name : _type
#define OTO_OPTIONS(_type, _name) \
    enum __attribute__((flag_enum, enum_extensibility(open))) _name : _type; \
    typedef enum _name _name; \
    enum __attribute__((flag_enum, enum_extensibility(open))) _name : _type

/* NSEvent.EventType */
OTO_ENUM(unsigned long, NSEventType) {
    NSEventTypeLeftMouseDown = 1,
    NSEventTypeLeftMouseUp = 2,
    NSEventTypeRightMouseDown = 3,
    NSEventTypeRightMouseUp = 4,
    NSEventTypeMouseMoved = 5,
    NSEventTypeLeftMouseDragged = 6,
    NSEventTypeRightMouseDragged = 7,
    NSEventTypeMouseEntered = 8,
    NSEventTypeMouseExited = 9,
    NSEventTypeKeyDown = 10,
    NSEventTypeKeyUp = 11,
    NSEventTypeFlagsChanged = 12,
    NSEventTypeAppKitDefined = 13,
    NSEventTypeSystemDefined = 14,
    NSEventTypeApplicationDefined = 15,
    NSEventTypePeriodic = 16,
    NSEventTypeCursorUpdate = 17,
    NSEventTypeScrollWheel = 22,
    NSEventTypeOtherMouseDown = 25,
    NSEventTypeOtherMouseUp = 26,
    NSEventTypeOtherMouseDragged = 27,
};

/* NSEvent.EventTypeMask: 1 << type */
OTO_OPTIONS(unsigned long long, NSEventMask) {
    NSEventMaskLeftMouseDown = 1ULL << 1,
    NSEventMaskLeftMouseUp = 1ULL << 2,
    NSEventMaskRightMouseDown = 1ULL << 3,
    NSEventMaskRightMouseUp = 1ULL << 4,
    NSEventMaskMouseMoved = 1ULL << 5,
    NSEventMaskLeftMouseDragged = 1ULL << 6,
    NSEventMaskRightMouseDragged = 1ULL << 7,
    NSEventMaskMouseEntered = 1ULL << 8,
    NSEventMaskMouseExited = 1ULL << 9,
    NSEventMaskKeyDown = 1ULL << 10,
    NSEventMaskKeyUp = 1ULL << 11,
    NSEventMaskFlagsChanged = 1ULL << 12,
    NSEventMaskAppKitDefined = 1ULL << 13,
    NSEventMaskSystemDefined = 1ULL << 14,
    NSEventMaskApplicationDefined = 1ULL << 15,
    NSEventMaskPeriodic = 1ULL << 16,
    NSEventMaskCursorUpdate = 1ULL << 17,
    NSEventMaskScrollWheel = 1ULL << 22,
    NSEventMaskOtherMouseDown = 1ULL << 25,
    NSEventMaskOtherMouseUp = 1ULL << 26,
    NSEventMaskOtherMouseDragged = 1ULL << 27,
    NSEventMaskAny = ~0ULL,
};

/* NSEvent.ModifierFlags */
OTO_OPTIONS(unsigned long, NSEventModifierFlags) {
    NSEventModifierFlagCapsLock = 1UL << 16,
    NSEventModifierFlagShift = 1UL << 17,
    NSEventModifierFlagControl = 1UL << 18,
    NSEventModifierFlagOption = 1UL << 19,
    NSEventModifierFlagCommand = 1UL << 20,
    NSEventModifierFlagNumericPad = 1UL << 21,
    NSEventModifierFlagHelp = 1UL << 22,
    NSEventModifierFlagFunction = 1UL << 23,
    NSEventModifierFlagDeviceIndependentFlagsMask = 0xffff0000UL,
};

/* NSWindow.StyleMask. Borderless is the empty set. */
OTO_OPTIONS(unsigned long, NSWindowStyleMask) {
    NSWindowStyleMaskTitled = 1 << 0,
    NSWindowStyleMaskClosable = 1 << 1,
    NSWindowStyleMaskMiniaturizable = 1 << 2,
    NSWindowStyleMaskResizable = 1 << 3,
    NSWindowStyleMaskUtilityWindow = 1 << 4,
    NSWindowStyleMaskDocModalWindow = 1 << 6,
    NSWindowStyleMaskNonactivatingPanel = 1 << 7,
    NSWindowStyleMaskTexturedBackground = 1 << 8,
};

/* NSWindow.BackingStoreType */
OTO_ENUM(unsigned long, NSBackingStoreType) {
    NSBackingStoreRetained = 0,
    NSBackingStoreNonretained = 1,
    NSBackingStoreBuffered = 2,
};

/* NSView.AutoresizingMask. NSViewNotSizable is the empty set. */
OTO_OPTIONS(unsigned long, NSAutoresizingMaskOptions) {
    NSViewMinXMargin __attribute__((swift_name("minXMargin"))) = 1,
    NSViewWidthSizable __attribute__((swift_name("width"))) = 2,
    NSViewMaxXMargin __attribute__((swift_name("maxXMargin"))) = 4,
    NSViewMinYMargin __attribute__((swift_name("minYMargin"))) = 8,
    NSViewHeightSizable __attribute__((swift_name("height"))) = 16,
    NSViewMaxYMargin __attribute__((swift_name("maxYMargin"))) = 32,
};

/* NSApplication.TerminateReply */
OTO_ENUM(unsigned long, NSApplicationTerminateReply) {
    NSTerminateCancel __attribute__((swift_name("terminateCancel"))) = 0,
    NSTerminateNow __attribute__((swift_name("terminateNow"))) = 1,
    NSTerminateLater __attribute__((swift_name("terminateLater"))) = 2,
};

/* NSWindow.OrderingMode */
OTO_ENUM(long, NSWindowOrderingMode) {
    NSWindowAbove = 1,
    NSWindowBelow = -1,
    NSWindowOut = 0,
};

#endif /* OTO_CAPPKIT_H */
