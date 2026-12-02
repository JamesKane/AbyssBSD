/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The text system's enumerations (PHASE5 T1), with the values Apple documents.
 * Included from CAppKit.h; see there for why they are in C.
 */
#ifndef OTO_CAPPKIT_TEXT_H
#define OTO_CAPPKIT_TEXT_H

/* NSParagraphStyle.LineBreakMode */
OTO_ENUM(long, NSLineBreakMode) {
    NSLineBreakByWordWrapping = 0,
    NSLineBreakByCharWrapping = 1,
    NSLineBreakByClipping = 2,
    NSLineBreakByTruncatingHead = 3,
    NSLineBreakByTruncatingTail = 4,
    NSLineBreakByTruncatingMiddle = 5,
};

/* NSWritingDirection */
OTO_ENUM(long, NSWritingDirection) {
    NSWritingDirectionNatural = -1,
    NSWritingDirectionLeftToRight = 0,
    NSWritingDirectionRightToLeft = 1,
};

/* NSUnderlineStyle (a style, with an optional pattern and by-word) */
OTO_OPTIONS(long, NSUnderlineStyle) {
    NSUnderlineStyleNone = 0x00,
    NSUnderlineStyleSingle = 0x01,
    NSUnderlineStyleThick = 0x02,
    NSUnderlineStyleDouble = 0x09,
    NSUnderlineStylePatternSolid = 0x0000,
    NSUnderlineStylePatternDot = 0x0100,
    NSUnderlineStylePatternDash = 0x0200,
    NSUnderlineStylePatternDashDot = 0x0300,
    NSUnderlineStylePatternDashDotDot = 0x0400,
    NSUnderlineStyleByWord = 0x8000,
};

/* NSTextStorage.EditActions */
OTO_OPTIONS(unsigned long, NSTextStorageEditActions) {
    NSTextStorageEditedAttributes = 1,
    NSTextStorageEditedCharacters = 2,
};

/* NSTextTab.TabType */
OTO_ENUM(unsigned long, NSTextTabType) {
    NSLeftTabStopType = 0,
    NSRightTabStopType = 1,
    NSCenterTabStopType = 2,
    NSDecimalTabStopType = 3,
};

/* NSSelectionAffinity */
OTO_ENUM(unsigned long, NSSelectionAffinity) {
    NSSelectionAffinityUpstream = 0,
    NSSelectionAffinityDownstream = 1,
};

/* NSSelectionGranularity */
OTO_ENUM(unsigned long, NSSelectionGranularity) {
    NSSelectByCharacter __attribute__((swift_name("selectByCharacter"))) = 0,
    NSSelectByWord __attribute__((swift_name("selectByWord"))) = 1,
    NSSelectByParagraph __attribute__((swift_name("selectByParagraph"))) = 2,
};

/* NSFindPanelAction: the tag of a Find menu item. */
OTO_ENUM(unsigned long, NSFindPanelAction) {
    NSFindPanelActionShowFindPanel = 1,
    NSFindPanelActionNext = 2,
    NSFindPanelActionPrevious = 3,
    NSFindPanelActionReplaceAll = 4,
    NSFindPanelActionReplace = 5,
    NSFindPanelActionReplaceAndFind = 6,
    NSFindPanelActionSetFindString = 7,
    NSFindPanelActionReplaceAllInSelection = 8,
    NSFindPanelActionSelectAll = 9,
    NSFindPanelActionSelectAllInSelection = 10,
};

/* NSFontTraitMask */
OTO_OPTIONS(unsigned long, NSFontTraitMask) {
    NSItalicFontMask __attribute__((swift_name("italicFontMask"))) = 0x00000001,
    NSBoldFontMask __attribute__((swift_name("boldFontMask"))) = 0x00000002,
    NSUnboldFontMask __attribute__((swift_name("unboldFontMask"))) = 0x00000004,
    NSNonStandardCharacterSetFontMask __attribute__((swift_name("nonStandardCharacterSetFontMask"))) = 0x00000008,
    NSNarrowFontMask __attribute__((swift_name("narrowFontMask"))) = 0x00000010,
    NSExpandedFontMask __attribute__((swift_name("expandedFontMask"))) = 0x00000020,
    NSCondensedFontMask __attribute__((swift_name("condensedFontMask"))) = 0x00000040,
    NSSmallCapsFontMask __attribute__((swift_name("smallCapsFontMask"))) = 0x00000080,
    NSPosterFontMask __attribute__((swift_name("posterFontMask"))) = 0x00000100,
    NSCompressedFontMask __attribute__((swift_name("compressedFontMask"))) = 0x00000200,
    NSFixedPitchFontMask __attribute__((swift_name("fixedPitchFontMask"))) = 0x00000400,
    NSUnitalicFontMask __attribute__((swift_name("unitalicFontMask"))) = 0x01000000,
};

#endif /* OTO_CAPPKIT_TEXT_H */
