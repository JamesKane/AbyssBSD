/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The drawing classes' enumerations (PHASE4 S1.3), in C as CAppKit.h's are
 * (ADR-0003). Included by CAppKit.h, which defines OTO_ENUM.
 *
 * The Swift spellings of the cases are those of Apple's public
 * documentation. The C identifiers below were not looked up, and the
 * numeric values are not shown on any page consulted: both are UNVERIFIED
 * and need checking against a Mac before the Objective-C face relies on
 * them.
 */
#ifndef OTO_CAPPKIT_DRAWING_H
#define OTO_CAPPKIT_DRAWING_H

/* NSCompositingOperation: the Porter-Duff operations and the two "plus"
 * ones. The blend modes (multiply, screen, ...) are not offered. */
OTO_ENUM(unsigned long, NSCompositingOperation) {
    NSCompositingOperationClear = 0,
    NSCompositingOperationCopy = 1,
    NSCompositingOperationSourceOver = 2,
    NSCompositingOperationSourceIn = 3,
    NSCompositingOperationSourceOut = 4,
    NSCompositingOperationSourceAtop = 5,
    NSCompositingOperationDestinationOver = 6,
    NSCompositingOperationDestinationIn = 7,
    NSCompositingOperationDestinationOut = 8,
    NSCompositingOperationDestinationAtop = 9,
    NSCompositingOperationXOR __attribute__((swift_name("xor"))) = 10,
    NSCompositingOperationPlusDarker = 11,
    NSCompositingOperationPlusLighter = 13,
};

/* NSBezierPath.LineCapStyle */
OTO_ENUM(unsigned long, NSBezierPathLineCapStyle) {
    NSBezierPathLineCapStyleButt = 0,
    NSBezierPathLineCapStyleRound = 1,
    NSBezierPathLineCapStyleSquare = 2,
};

/* NSBezierPath.LineJoinStyle */
OTO_ENUM(unsigned long, NSBezierPathLineJoinStyle) {
    NSBezierPathLineJoinStyleMiter = 0,
    NSBezierPathLineJoinStyleRound = 1,
    NSBezierPathLineJoinStyleBevel = 2,
};

/* NSBezierPath.WindingRule */
OTO_ENUM(unsigned long, NSBezierPathWindingRule) {
    NSBezierPathWindingRuleNonZero = 0,
    NSBezierPathWindingRuleEvenOdd = 1,
};

/* NSBezierPath.ElementType (quadratic curves are not offered) */
OTO_ENUM(unsigned long, NSBezierPathElement) {
    NSBezierPathElementMoveTo = 0,
    NSBezierPathElementLineTo = 1,
    NSBezierPathElementCubicCurveTo = 2,
    NSBezierPathElementClosePath = 3,
};

#endif /* OTO_CAPPKIT_DRAWING_H */
