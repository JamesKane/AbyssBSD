// SPDX-License-Identifier: BSD-2-Clause
// A Mach-O ObjC client of the Swift-built AppKit slice, written the way a
// Jaguar-era Cocoa program would be. Declares the classes it uses (as an
// app's AppKit.h would) rather than importing a Swift-generated header.
#include <objc/NSObject.h>
#include <CoreGraphics/CGGeometry.h>

@class NSWindow;
@protocol NSWindowDelegate <NSObject>
- (BOOL)windowShouldClose:(NSWindow *)sender;
@end

@interface NSResponder : NSObject
@end
@interface NSView : NSResponder
- (instancetype)initWithFrame:(CGRect)frame;
- (void)addSubview:(NSView *)view;
@end
@interface NSButton : NSView
@property (weak) id target;
@property SEL action;
- (void)performClick:(id)sender;
@end
@interface NSWindow : NSResponder
- (instancetype)initWithContentRect:(CGRect)r styleMask:(unsigned long)s backing:(unsigned long)b defer:(BOOL)d;
@property (weak) id<NSWindowDelegate> delegate;
@property (strong) NSView *contentView;
@property (readonly) BOOL isVisible;
- (void)performClose:(id)sender;
- (void)makeKeyAndOrderFront:(id)sender;
@end

@interface Controller : NSObject <NSWindowDelegate>
@end
@implementation Controller
- (void)buttonPressed:(id)sender {}
- (BOOL)windowShouldClose:(NSWindow *)sender { return YES; }
@end

int main(void) {
    CGRect r = {{0, 0}, {400, 300}};
    NSWindow *w = [[NSWindow alloc] initWithContentRect:r styleMask:3 backing:2 defer:NO];
    Controller *c = [Controller new];
    w.delegate = c;
    NSButton *b = [[NSButton alloc] initWithFrame:(CGRect){{10, 10}, {80, 20}}];
    b.target = c;
    b.action = @selector(buttonPressed:);
    if (w.contentView == nil) return 2;     /* a new window has a content view */
    [w.contentView addSubview:b];
    [b performClick:nil];
    [w makeKeyAndOrderFront:nil];
    [w performClose:nil];
    return w.isVisible ? 1 : 0;
}
