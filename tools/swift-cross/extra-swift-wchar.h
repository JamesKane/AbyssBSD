// Workaround for the clang 21 header modules and libc++ wchar.h clash on FreeBSD (as in the FreeBSD ports'
// lang/swift6). It has no include guard on purpose: several copies sit on one include path (the LLVM include
// directory, each resource directory, the SDK), each passes on to the next with include_next, and the last one
// reaches libc++'s own wchar.h. With a guard, the second copy would swallow the first one's include_next.
#define _WCHAR_H_CPLUSPLUS_98_CONFORMANCE_ 1
#include_next <wchar.h>
