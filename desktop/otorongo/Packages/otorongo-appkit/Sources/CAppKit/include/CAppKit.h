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

/* DistributedNotificationCenter's SuspensionBehavior and Options. Apple's
 * pages give no values; these are ours (Proposed). */
OTO_ENUM(unsigned long, NSNotificationSuspensionBehavior) {
    NSNotificationSuspensionBehaviorDrop __attribute__((swift_name("drop"))) = 1,
    NSNotificationSuspensionBehaviorCoalesce __attribute__((swift_name("coalesce"))) = 2,
    NSNotificationSuspensionBehaviorHold __attribute__((swift_name("hold"))) = 3,
    NSNotificationSuspensionBehaviorDeliverImmediately __attribute__((swift_name("deliverImmediately"))) = 4,
};
OTO_OPTIONS(unsigned long, NSDistributedNotificationOptions) {
    NSDistributedNotificationDeliverImmediately __attribute__((swift_name("deliverImmediately"))) = 1,
    NSDistributedNotificationPostToAllSessions __attribute__((swift_name("postToAllSessions"))) = 2,
};

/* NSPasteboard.WritingOptions and ReadingOptions. Apple's pages give no
 * values; these are ours (Proposed). Reading as data is none of them. */
OTO_OPTIONS(unsigned long, NSPasteboardWritingOptions) {
    NSPasteboardWritingPromised __attribute__((swift_name("promised"))) = 512,
};
OTO_OPTIONS(unsigned long, NSPasteboardReadingOptions) {
    NSPasteboardReadingAsString __attribute__((swift_name("asString"))) = 1,
    NSPasteboardReadingAsPropertyList __attribute__((swift_name("asPropertyList"))) = 2,
    NSPasteboardReadingAsKeyedArchive __attribute__((swift_name("asKeyedArchive"))) = 4,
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
    /* No effect, as Apple's page says; the value is unverified. */
    NSWindowStyleMaskUnifiedTitleAndToolbar = 1 << 12,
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

/* The values of the four enums that follow (NSApplicationDelegateReply,
   NSImageAlignment, NSTableViewRowSizeStyle, NSWindowButton) are unverified:
   Apple's public pages name the cases and give no values. */

/* NSApplication.DelegateReply */
OTO_ENUM(unsigned long, NSApplicationDelegateReply) {
    NSApplicationDelegateReplySuccess __attribute__((swift_name("success"))) = 0,
    NSApplicationDelegateReplyCancel __attribute__((swift_name("cancel"))) = 1,
    NSApplicationDelegateReplyFailure __attribute__((swift_name("failure"))) = 2,
};

/* NSImageAlignment */
OTO_ENUM(unsigned long, NSImageAlignment) {
    NSImageAlignCenter __attribute__((swift_name("alignCenter"))) = 0,
    NSImageAlignTop __attribute__((swift_name("alignTop"))) = 1,
    NSImageAlignTopLeft __attribute__((swift_name("alignTopLeft"))) = 2,
    NSImageAlignTopRight __attribute__((swift_name("alignTopRight"))) = 3,
    NSImageAlignLeft __attribute__((swift_name("alignLeft"))) = 4,
    NSImageAlignBottom __attribute__((swift_name("alignBottom"))) = 5,
    NSImageAlignBottomLeft __attribute__((swift_name("alignBottomLeft"))) = 6,
    NSImageAlignBottomRight __attribute__((swift_name("alignBottomRight"))) = 7,
    NSImageAlignRight __attribute__((swift_name("alignRight"))) = 8,
};

/* NSTableView.RowSizeStyle */
OTO_ENUM(long, NSTableViewRowSizeStyle) {
    NSTableViewRowSizeStyleDefault __attribute__((swift_name("default"))) = -1,
    NSTableViewRowSizeStyleCustom __attribute__((swift_name("custom"))) = 0,
    NSTableViewRowSizeStyleSmall __attribute__((swift_name("small"))) = 1,
    NSTableViewRowSizeStyleMedium __attribute__((swift_name("medium"))) = 2,
    NSTableViewRowSizeStyleLarge __attribute__((swift_name("large"))) = 3,
};

/* NSWindow.ButtonType */
OTO_ENUM(unsigned long, NSWindowButton) {
    NSWindowCloseButton __attribute__((swift_name("closeButton"))) = 0,
    NSWindowMiniaturizeButton __attribute__((swift_name("miniaturizeButton"))) = 1,
    NSWindowZoomButton __attribute__((swift_name("zoomButton"))) = 2,
    NSWindowToolbarButton __attribute__((swift_name("toolbarButton"))) = 3,
    NSWindowDocumentIconButton __attribute__((swift_name("documentIconButton"))) = 4,
    NSWindowDocumentVersionsButton __attribute__((swift_name("documentVersionsButton"))) = 6,
    NSWindowFullScreenButton __attribute__((swift_name("fullScreenButton"))) = 7,
};

/* NSImageScaling */
OTO_ENUM(unsigned long, NSImageScaling) {
    NSImageScaleProportionallyDown __attribute__((swift_name("scaleProportionallyDown"))) = 0,
    NSImageScaleAxesIndependently __attribute__((swift_name("scaleAxesIndependently"))) = 1,
    NSImageScaleNone __attribute__((swift_name("scaleNone"))) = 2,
    NSImageScaleProportionallyUpOrDown __attribute__((swift_name("scaleProportionallyUpOrDown"))) = 3,
};

/* NSSegmentedControl.SwitchTracking */
OTO_ENUM(unsigned long, NSSegmentSwitchTracking) {
    NSSegmentSwitchTrackingSelectOne __attribute__((swift_name("selectOne"))) = 0,
    NSSegmentSwitchTrackingSelectAny __attribute__((swift_name("selectAny"))) = 1,
    NSSegmentSwitchTrackingMomentary __attribute__((swift_name("momentary"))) = 2,
    NSSegmentSwitchTrackingMomentaryAccelerator __attribute__((swift_name("momentaryAccelerator"))) = 3,
};

/* NSView.BackgroundStyle */
OTO_ENUM(long, NSBackgroundStyle) {
    NSBackgroundStyleNormal __attribute__((swift_name("normal"))) = 0,
    NSBackgroundStyleEmphasized __attribute__((swift_name("emphasized"))) = 1,
    NSBackgroundStyleRaised __attribute__((swift_name("raised"))) = 2,
    NSBackgroundStyleLowered __attribute__((swift_name("lowered"))) = 3,
};

/* NSTableView.DropOperation */
OTO_ENUM(unsigned long, NSTableViewDropOperation) {
    NSTableViewDropOn __attribute__((swift_name("on"))) = 0,
    NSTableViewDropAbove __attribute__((swift_name("above"))) = 1,
};

/* NSTableView.DraggingDestinationFeedbackStyle. The values are unverified:
   Apple's public pages name the cases and give no values. */
OTO_ENUM(long, NSTableViewDraggingDestinationFeedbackStyle) {
    NSTableViewDraggingDestinationFeedbackStyleNone __attribute__((swift_name("none"))) = -1,
    NSTableViewDraggingDestinationFeedbackStyleRegular __attribute__((swift_name("regular"))) = 0,
    NSTableViewDraggingDestinationFeedbackStyleSourceList __attribute__((swift_name("sourceList"))) = 1,
    NSTableViewDraggingDestinationFeedbackStyleGap __attribute__((swift_name("gap"))) = 2,
};

/* NSApplication.ModalResponse: a typed integer. The values are unverified:
   Apple's public pages name the constants and give no values. */
typedef long NSModalResponse __attribute__((swift_wrapper(struct)));
static const NSModalResponse NSModalResponseOK = 1;
static const NSModalResponse NSModalResponseCancel = 0;
static const NSModalResponse NSModalResponseStop = -1000;
static const NSModalResponse NSModalResponseAbort = -1001;
static const NSModalResponse NSModalResponseContinue = -1002;
static const NSModalResponse NSAlertFirstButtonReturn = 1000;
static const NSModalResponse NSAlertSecondButtonReturn = 1001;
static const NSModalResponse NSAlertThirdButtonReturn = 1002;

/* NSAlert.Style. The values are unverified, as the page gives none. */
OTO_ENUM(unsigned long, NSAlertStyle) {
    NSAlertStyleWarning __attribute__((swift_name("warning"))) = 0,
    NSAlertStyleInformational __attribute__((swift_name("informational"))) = 1,
    NSAlertStyleCritical __attribute__((swift_name("critical"))) = 2,
};

/* NSApplication.ActivationOptions */
OTO_OPTIONS(unsigned long, NSApplicationActivationOptions) {
    NSApplicationActivateAllWindows __attribute__((swift_name("activateAllWindows"))) = 1 << 0,
    NSApplicationActivateIgnoringOtherApps __attribute__((swift_name("activateIgnoringOtherApps"))) = 1 << 1,
};

/* NSApplication.ActivationPolicy */
OTO_ENUM(long, NSApplicationActivationPolicy) {
    NSApplicationActivationPolicyRegular __attribute__((swift_name("regular"))) = 0,
    NSApplicationActivationPolicyAccessory __attribute__((swift_name("accessory"))) = 1,
    NSApplicationActivationPolicyProhibited __attribute__((swift_name("prohibited"))) = 2,
};

/* NSWindow.OrderingMode */
OTO_ENUM(long, NSWindowOrderingMode) {
    NSWindowAbove = 1,
    NSWindowBelow = -1,
    NSWindowOut = 0,
};

/* ---- Controls (P3.5) ---- */

/* NSButton.ButtonType */
OTO_ENUM(unsigned long, NSButtonType) {
    NSButtonTypeMomentaryLight = 0,
    NSButtonTypePushOnPushOff = 1,
    NSButtonTypeToggle = 2,
    NSButtonTypeSwitch = 3,
    NSButtonTypeRadio = 4,
    NSButtonTypeMomentaryChange = 5,
    NSButtonTypeOnOff = 6,
    NSButtonTypeMomentaryPushIn = 7,
};

/* NSButton.BezelStyle (Jaguar's styles; later ones are not offered) */
OTO_ENUM(unsigned long, NSBezelStyle) {
    NSBezelStyleRounded = 1,
    NSBezelStyleRegularSquare = 2,
    NSBezelStyleThickSquare = 3,
    NSBezelStyleThickerSquare = 4,
    NSBezelStyleDisclosure = 5,
    NSBezelStyleShadowlessSquare = 6,
    NSBezelStyleCircular = 7,
};

/* NSControl.StateValue: a typed integer, as the modern SDK imports it. */
typedef long NSControlStateValue __attribute__((swift_wrapper(struct)));
static const NSControlStateValue NSControlStateValueMixed = -1;
static const NSControlStateValue NSControlStateValueOff = 0;
static const NSControlStateValue NSControlStateValueOn = 1;

/* NSControl.ControlSize */
OTO_ENUM(unsigned long, NSControlSize) {
    NSControlSizeRegular = 0,
    NSControlSizeSmall = 1,
    NSControlSizeMini = 2,
};

/* NSTextAlignment (macOS values) */
OTO_ENUM(long, NSTextAlignment) {
    NSTextAlignmentLeft = 0,
    NSTextAlignmentRight = 1,
    NSTextAlignmentCenter = 2,
    NSTextAlignmentJustified = 3,
    NSTextAlignmentNatural = 4,
};

/* NSSlider.TickMarkPosition */
OTO_ENUM(unsigned long, NSTickMarkPosition) {
    NSTickMarkPositionBelow = 0,
    NSTickMarkPositionAbove = 1,
    NSTickMarkPositionLeading = 1,
    NSTickMarkPositionTrailing = 0,
};

/* NSBox.BoxType */
OTO_ENUM(unsigned long, NSBoxType) {
    NSBoxPrimary __attribute__((swift_name("primary"))) = 0,
    NSBoxSecondary __attribute__((swift_name("secondary"))) = 1,
    NSBoxSeparator __attribute__((swift_name("separator"))) = 2,
    NSBoxOldStyle __attribute__((swift_name("oldStyle"))) = 3,
    NSBoxCustom __attribute__((swift_name("custom"))) = 4,
};

/* NSBox.TitlePosition */
OTO_ENUM(unsigned long, NSTitlePosition) {
    NSNoTitle __attribute__((swift_name("noTitle"))) = 0,
    NSAboveTop __attribute__((swift_name("aboveTop"))) = 1,
    NSAtTop __attribute__((swift_name("atTop"))) = 2,
    NSBelowTop __attribute__((swift_name("belowTop"))) = 3,
    NSAboveBottom __attribute__((swift_name("aboveBottom"))) = 4,
    NSAtBottom __attribute__((swift_name("atBottom"))) = 5,
    NSBelowBottom __attribute__((swift_name("belowBottom"))) = 6,
};

/* NSToolbar.DisplayMode and .SizeMode. The values are unverified. */
OTO_ENUM(unsigned long, NSToolbarDisplayMode) {
    NSToolbarDisplayModeDefault = 0,
    NSToolbarDisplayModeIconAndLabel = 1,
    NSToolbarDisplayModeIconOnly = 2,
    NSToolbarDisplayModeLabelOnly = 3,
};

OTO_ENUM(unsigned long, NSToolbarSizeMode) {
    NSToolbarSizeModeDefault = 0,
    NSToolbarSizeModeRegular = 1,
    NSToolbarSizeModeSmall = 2,
};

/* Drag and drop. The values are unverified. */
OTO_OPTIONS(unsigned long, NSDragOperation) {
    NSDragOperationNone = 0,
    NSDragOperationCopy = 1,
    NSDragOperationLink = 2,
    NSDragOperationGeneric = 4,
    NSDragOperationPrivate = 8,
    NSDragOperationMove = 16,
    NSDragOperationDelete = 32,
    NSDragOperationEvery = ~0UL,
};

OTO_ENUM(long, NSDraggingContext) {
    NSDraggingContextOutsideApplication = 0,
    NSDraggingContextWithinApplication = 1,
};

/* NSScroller.Part */
OTO_ENUM(unsigned long, NSScrollerPart) {
    NSScrollerNoPart = 0,
    NSScrollerDecrementPage = 1,
    NSScrollerKnob = 2,
    NSScrollerIncrementPage = 3,
    NSScrollerDecrementLine = 4,
    NSScrollerIncrementLine = 5,
    NSScrollerKnobSlot = 6,
};

/* NSScroller.Style (10.7): only legacy is drawn, the one Jaguar had. */
OTO_ENUM(long, NSScrollerStyle) {
    NSScrollerStyleLegacy = 0,
    NSScrollerStyleOverlay = 1,
};

/* NSBorderType */
OTO_ENUM(unsigned long, NSBorderType) {
    NSNoBorder __attribute__((swift_name("noBorder"))) = 0,
    NSLineBorder __attribute__((swift_name("lineBorder"))) = 1,
    NSBezelBorder __attribute__((swift_name("bezelBorder"))) = 2,
    NSGrooveBorder __attribute__((swift_name("grooveBorder"))) = 3,
};

/* NSTextMovement: how editing in a field ended. */
typedef long NSTextMovement __attribute__((swift_wrapper(struct)));
static const NSTextMovement NSTextMovementOther = 0;
static const NSTextMovement NSTextMovementReturn = 0x10;
static const NSTextMovement NSTextMovementTab = 0x11;
static const NSTextMovement NSTextMovementBacktab = 0x12;
static const NSTextMovement NSTextMovementCancel = 0x17;

/* ---- Drawing (PHASE4 S1.3) ---- */
#include "CAppKitDrawing.h"

/* ---- Text (PHASE5 T1) ---- */
#include "CAppKitText.h"

#endif /* OTO_CAPPKIT_H */
