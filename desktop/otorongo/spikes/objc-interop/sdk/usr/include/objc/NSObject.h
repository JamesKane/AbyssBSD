// SPDX-License-Identifier: BSD-2-Clause
// Clean-room minimal NSObject root class declaration (spike).
#ifndef OTO_SPIKE_NSOBJECT_H
#define OTO_SPIKE_NSOBJECT_H
#include <objc/objc.h>

@protocol NSObject
- (BOOL)isEqual:(id)object;
@property (readonly) unsigned long hash;
@property (readonly) Class superclass;
- (Class)class;
- (instancetype)self;
- (BOOL)isKindOfClass:(Class)aClass;
- (BOOL)respondsToSelector:(SEL)aSelector;
- (id)performSelector:(SEL)aSelector;
- (id)performSelector:(SEL)aSelector withObject:(id)object;
@end

__attribute__((objc_root_class))
@interface NSObject <NSObject> {
    Class isa;
}
+ (instancetype)alloc;
+ (instancetype)new;
+ (Class)class;
- (instancetype)init;
- (void)dealloc;
@end
#endif
