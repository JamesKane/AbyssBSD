// SPDX-License-Identifier: BSD-2-Clause
// C-level AppKit types shared by the native and Apple-triple builds.
// Option sets and enums live here (as NS_OPTIONS/NS_ENUM do in AppKit), so
// they are ObjC-representable on Apple triples and import as Swift OptionSet
// on every platform.
#ifndef OTO_APPKITTYPES_H
#define OTO_APPKITTYPES_H
// ClangImporter turns this pattern into a Swift OptionSet only when the
// macro is literally named NS_OPTIONS or CF_OPTIONS (it checks the macro name).
#ifndef NS_OPTIONS
// C form (as swift-corelibs CFAvailability.h does it): the leading int
// typedef swallows the caller's `typedef`; then a named fixed-type enum.
#define NS_OPTIONS(_type, _name) int __NS_OPTIONS_##_name; \
  enum __attribute__((flag_enum, enum_extensibility(open))) _name : _type; \
  typedef enum _name _name; enum _name : _type
#endif

typedef NS_OPTIONS(unsigned long, NSWindowStyleMask) {
  NSWindowStyleMaskBorderless = 0,
  NSWindowStyleMaskTitled = 1 << 0,
  NSWindowStyleMaskClosable = 1 << 1,
  NSWindowStyleMaskMiniaturizable = 1 << 2,
  NSWindowStyleMaskResizable = 1 << 3,
};
#endif
