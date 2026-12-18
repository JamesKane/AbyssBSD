// SPDX-License-Identifier: BSD-2-Clause
// Clean-room minimal Objective-C runtime types for the Otorongo ObjC-interop
// spike. Written from the publicly documented Apple ObjC 2.0 ABI; not derived
// from Apple SDK headers, objc4 (APSL) or any GPL source.
#ifndef OTO_SPIKE_OBJC_H
#define OTO_SPIKE_OBJC_H

typedef struct objc_class *Class;
typedef struct objc_object { Class isa; } *id;
typedef struct objc_selector *SEL;
typedef id (*IMP)(id, SEL, ...);

#if defined(__arm64__) || defined(__aarch64__)
typedef _Bool BOOL;
#else
typedef signed char BOOL;
#endif
#define YES ((BOOL)1)
#define NO  ((BOOL)0)

#ifndef nil
#define nil ((id)0)
#endif

#ifdef __cplusplus
extern "C" {
#endif
SEL sel_registerName(const char *str);
const char *sel_getName(SEL sel);
BOOL sel_isEqual(SEL a, SEL b);
Class objc_getClass(const char *name);
const char *class_getName(Class cls);
#ifdef __cplusplus
}
#endif
#endif
