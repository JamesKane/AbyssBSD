// SPDX-License-Identifier: BSD-2-Clause
// Clean-room minimal Quartz geometry types (spike). Layout per the public ABI.
#ifndef OTO_SPIKE_CGGEOMETRY_H
#define OTO_SPIKE_CGGEOMETRY_H
typedef double CGFloat;
struct CGPoint { CGFloat x; CGFloat y; };
typedef struct CGPoint CGPoint;
struct CGSize { CGFloat width; CGFloat height; };
typedef struct CGSize CGSize;
struct CGRect { CGPoint origin; CGSize size; };
typedef struct CGRect CGRect;
#endif
