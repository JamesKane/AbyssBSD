#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
#
# Scan the public Swift declarations of AppKit, CoreGraphics and the small
# Foundation-adjacent kits and write docs/API-COVERAGE.md (PHASE7 S5).
#
#   python3 -I tools/docs/api-coverage.py > docs/API-COVERAGE.md
#   python3 -I tools/docs/api-coverage.py --check      # exit 1 if the file is stale
#
# It reads source text, not the compiler's symbol graph, so it is a
# survey and not a proof: a line scanner that tracks braces, `public` and
# `open` access, `extension`s, and `@_spi`. It leaves out `package` and
# internal declarations, `@_spi(...)` ones and names that start with `_`.
# "Partial" is taken from each file's header comment: a sentence that says
# something is "not built", "not there", "unverified" and the like. The
# sentence is quoted so a reader can judge it; the script does not.
#
# The list of classes FRAMEWORKS §1 puts in scope for Mac OS X 10.2 is
# checked against what was found, and the absences are what is missing.

import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

# (label, directory under Packages/, what it is)
MODULES = [
    ("AppKit", "otorongo-appkit/Sources/AppKit", "`import AppKit`"),
    ("OtoRuntime", "otorongo-appkit/Sources/OtoRuntime", "`Selector`, `@Responder`, action tables (re-exported by AppKit)"),
    ("CoreGraphics", "otorongo-coregraphics/Sources/CoreGraphics", "`import CoreGraphics` (re-exported by AppKit)"),
    ("OtoUndo", "otorongo-text/Sources/OtoUndo", "`UndoManager` (Foundation has none); `import OtoUndo`"),
]

# FRAMEWORKS §1, the "In (10.2)" column: each entry is the spellings that count.
EXPECTED = [
    ["NSApplication"], ["NSWindow"], ["NSPanel"], ["NSView"], ["NSResponder"], ["NSEvent"], ["NSCursor"],
    ["NSScreen"], ["NSControl"], ["NSCell"], ["NSButton"], ["NSPopUpButton"], ["NSSlider"], ["NSTextField"],
    ["NSSecureTextField"], ["NSComboBox"], ["NSStepper"], ["NSProgressIndicator"], ["NSColorWell"],
    ["NSMatrix"], ["NSForm"], ["NSTabView"], ["NSBox"], ["NSSplitView"], ["NSImageView"],
    ["NSScrollView"], ["NSClipView"], ["NSScroller"], ["NSTableView"], ["NSOutlineView"], ["NSBrowser"],
    ["NSMenu"], ["NSMenuItem"], ["NSStatusBar"], ["NSStatusItem"], ["NSToolbar"], ["NSDrawer"],
    ["NSTextView"], ["NSTextStorage"], ["NSLayoutManager"], ["NSTextContainer"], ["NSFont"],
    ["NSFontManager"], ["NSParagraphStyle"], ["NSRulerView"], ["NSDocument"], ["NSDocumentController"],
    ["NSWindowController"], ["NSUndoManager", "UndoManager"], ["NSOpenPanel"], ["NSSavePanel"], ["NSAlert"],
    ["NSColorPanel"], ["NSFontPanel"], ["NSPrintPanel"], ["NSImage"], ["NSBitmapImageRep"], ["NSColor"],
    ["NSBezierPath"], ["NSGraphicsContext"], ["NSAffineTransform"], ["NSPasteboard"],
    ["NSDraggingSource"], ["NSDraggingDestination"], ["NSWorkspace"],
    ["NSNib"], ["NSTextAttachment"], ["NSTabViewItem"], ["NSSearchField"],
    ["NSSegmentedControl"], ["NSTableColumn"], ["NSTableHeaderView"],
    ["NSAttributedString"], ["NSDistributedNotificationCenter", "DistributedNotificationCenter"],
    ["CGContext"], ["CGPath"], ["CGMutablePath"], ["CGColor"], ["CGColorSpace"], ["CGImage"], ["CGGradient"],
    ["CGShading"], ["CGPDFDocument", "CGPDFContext"], ["CGDataProvider"], ["CGLayer"],
]
# Later than 10.2 (or not in FRAMEWORKS §1's table) but what a Mac developer reaches for; reported separately.
ALSO_LOOKED_FOR = [
    "NSTrackingArea", "NSLayoutConstraint", "NSStackView", "NSPopover", "NSVisualEffectView", "NSCollectionView",
    "NSPrintOperation", "NSPrintInfo", "NSSound", "NSTextInputClient", "NSUserDefaultsController", "NSObjectController",
    "NSArrayController", "NSTextAttachmentCell", "NSTouchBar", "NSGestureRecognizer", "NSAppearance", "NSViewController",
    "NSStoryboard", "NSDockTile", "NSSharingService", "CALayer", "CIImage", "CGPDFDocument",
]

# Defined by the toolchain's Foundation, so not found here by design.
FROM_FOUNDATION = {"NSAttributedString", "NSAffineTransform"}

# Every type name declared at any access level: an extension of one of these that isn't public is not API.
ALL_DECLARED = set()

ATTR = re.compile(r'@\w+(?:\([^)]*\))?')
MODS = {"public", "open", "package", "internal", "fileprivate", "private", "final", "indirect", "override",
        "static", "class", "required", "convenience", "mutating", "nonmutating", "dynamic", "lazy", "weak",
        "unowned", "optional", "nonisolated", "isolated", "borrowing", "consuming", "prefix", "postfix",
        "infix", "distributed", "unsafe", "private(set)", "internal(set)", "public(set)", "fileprivate(set)",
        "package(set)", "open(set)"}
TYPE_KW = {"class", "struct", "enum", "protocol", "actor", "extension", "typealias"}

NOTE = re.compile(
    r"not built|not there|not as on a mac|unverified|not implemented|not yet|stored, not|kept, not|"
    r"isn't built|aren't built|only the first|only a rectangle|top-tab|not acted on|not supported",
    re.I)


def strip_code(line, state):
    """The line without comments and string contents; `state` carries a block comment or raw string over lines."""
    out = []
    i, n = 0, len(line)
    while i < n:
        if state.get("block"):
            j = line.find("*/", i)
            if j < 0:
                return "".join(out)
            state["block"] = False
            i = j + 2
            continue
        if state.get("multi"):
            j = line.find('"""', i)
            if j < 0:
                return "".join(out)
            state["multi"] = False
            i = j + 3
            continue
        c = line[i]
        if line.startswith("//", i):
            break
        if line.startswith("/*", i):
            state["block"] = True
            i += 2
            continue
        if line.startswith('"""', i):
            state["multi"] = True
            i += 3
            continue
        if c == '"':
            i += 1
            while i < n and line[i] != '"':
                i += 2 if line[i] == "\\" else 1
            i += 1
            out.append('""')
            continue
        out.append(c)
        i += 1
    return "".join(out)


def header_notes(text):
    """Sentences of the file's leading comment that say something is missing or unchecked."""
    lines = []
    for l in text.splitlines():
        s = l.strip()
        if s.startswith("// SPDX") or s == "//":
            lines.append("") if s == "//" else None
            continue
        if not s.startswith("//"):
            if s == "" and not lines:
                continue
            break
        lines.append(s[2:].strip())
    body = " ".join(x for x in lines if x)
    body = re.sub(r"\s+", " ", body)
    sentences = re.split(r"(?<=[.;:])\s+(?=[A-Z*(`])", body)
    out = []
    for s in sentences:
        if NOTE.search(s):
            s = s.replace("|", "\\|").strip()
            out.append(s if len(s) <= 320 else s[:317] + "...")
    return out


def split_params(s):
    parts, depth, cur = [], 0, ""
    for ch in s:
        if ch in "([<{":
            depth += 1
        elif ch in ")]>}":
            depth -= 1 if not (ch == ">" and cur.endswith("-")) else 0
        if ch == "," and depth == 0:
            parts.append(cur)
            cur = ""
        else:
            cur += ch
    if cur.strip():
        parts.append(cur)
    return parts


def labels(sig):
    """`(a: Int, _ b: Int)` -> `a:_:`"""
    depth, start = 0, None
    for i, ch in enumerate(sig):
        if ch == "(":
            if depth == 0:
                start = i + 1
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0 and start is not None:
                inner = sig[start:i]
                out = ""
                for p in split_params(inner):
                    head = p.split(":", 1)[0].split()
                    out += (head[0] if head else "_") + ":"
                return out
    return None


def parse_modifiers(rest):
    """Strip attributes and modifiers; return (mods, attrs, remainder)."""
    attrs, mods = [], []
    while True:
        rest = rest.lstrip()
        m = ATTR.match(rest)
        if m:
            attrs.append(m.group(0))
            rest = rest[m.end():]
            continue
        w = re.match(r"([a-z]+(?:\(set\))?)", rest)
        if w and w.group(1) in MODS:
            word = w.group(1)
            # `class` is a modifier only when a member keyword follows (class func, class var).
            if word == "class" and not re.match(r"class\s+(func|var|let|subscript|final|override|open|public)", rest):
                break
            mods.append(word)
            rest = rest[w.end():]
            continue
        break
    return mods, attrs, rest.lstrip()


class Scope:
    def __init__(self, kind, name, public, depth, ext_public=False, spi=False):
        self.kind, self.name, self.public, self.depth = kind, name, public, depth
        self.ext_public, self.spi = ext_public, spi


def scan_file(path, types, members, exts):
    text = open(path, encoding="utf-8").read()
    lines = text.splitlines()
    state = {}
    depth = 0
    stack = []  # open scopes, innermost last
    pending = None  # a type declaration whose `{` is on a later line
    attrs_before = []
    fname = os.path.basename(path)
    ifdepth = 0
    for idx, raw in enumerate(lines):
        code = strip_code(raw, state)
        stripped = code.strip()
        if stripped.startswith("#"):
            continue
        delta = code.count("{") - code.count("}")
        if stripped == "":
            continue
        # A line of attributes only applies to the next declaration.
        if re.fullmatch(r"(?:@\w+(?:\([^)]*\))?\s*)+", stripped):
            attrs_before += ATTR.findall(stripped)
            depth += delta
            continue
        scope = stack[-1] if stack else None
        direct = (scope is None and depth == 0) or (scope is not None and depth == scope.depth)
        mods, attrs, rest = parse_modifiers(code)
        attrs = attrs_before + attrs
        attrs_before = []
        spi = any(a.startswith("@_spi") for a in attrs) or (scope is not None and scope.spi)
        unavailable = any("unavailable" in a for a in attrs)
        is_public = ("public" in mods or "open" in mods)
        non_public = any(m in mods for m in ("package", "internal", "fileprivate", "private"))
        opened = False
        if pending is not None and "{" in code:
            pending.depth = depth + 1
            stack.append(pending)
            pending = None
            opened = True
        elif direct:
            kw = re.match(r"(class|struct|enum|protocol|actor|extension|typealias)\s+([A-Za-z_][\w.]*)", rest)
            if kw:
                kind, name = kw.group(1), kw.group(2)
                if kind != "extension":
                    ALL_DECLARED.add(name.split(".")[-1])
                parent_pub = scope is None or scope.public or scope.kind == "extension"
                if kind == "extension":
                    sc = Scope("extension", name, is_public, depth + 1, ext_public=is_public, spi=spi)
                    sc.public = True  # members decide for themselves
                    if re.search(r":[^{]*\b(Sendable|Equatable)\b", rest) is not None:
                        pass
                else:
                    vis = is_public or (scope is not None and scope.kind == "extension" and scope.ext_public)
                    show = vis and parent_pub and not spi and not name.startswith("_") and not unavailable and not non_public
                    if scope is not None and scope.kind == "protocol":
                        show = False
                    full = (scope.name + "." + name) if scope is not None and scope.kind in ("class", "struct", "enum", "protocol", "actor", "extension") else name
                    if kind == "extension":
                        pass
                    elif show:
                        header = rest.split("{")[0]
                        inherits = ""
                        if kind != "typealias":
                            m = re.match(r"[^:{]*?(?:<[^>]*>)?\s*:\s*([^{]*?)\s*(?:where\b.*)?$", header)
                            inherits = m.group(1).strip() if m else ""
                        if kind == "typealias":
                            m = re.match(r"typealias\s+\S+\s*=\s*(.*)", rest)
                            inherits = m.group(1).strip() if m else ""
                        types.setdefault(full, {"kind": kind, "inherits": inherits, "file": fname})
                    sc = Scope(kind, full, show or (scope is not None and scope.kind == "protocol" and False), depth + 1, spi=spi)
                if kind == "typealias":
                    # no body unless a closure type; do not push
                    depth += delta
                    continue
                if "{" in code:
                    stack.append(sc)
                    opened = True
                    if kind == "enum" and show and delta == 0 and "case " in code:
                        body = code[code.find("{") + 1:code.rfind("}")]
                        for cm in re.finditer(r"\bcase\s+([^;]*)", body):
                            for part in cm.group(1).split(","):
                                nm = re.match(r"\s*([A-Za-z_]\w*)", part)
                                if nm and not nm.group(1).startswith("_"):
                                    members.setdefault(full, set()).add(nm.group(1))
                else:
                    sc.depth = depth + 1
                    pending = sc
            elif scope is not None and scope.kind in ("class", "struct", "enum", "protocol", "actor", "extension"):
                record_member(path, fname, scope, mods, rest, lines, idx, is_public, non_public, spi, unavailable, members, exts)
            elif scope is None:
                # top-level functions, variables, operators
                if (is_public) and not spi and not unavailable:
                    m = re.match(r"(func|var|let)\s+([A-Za-z_]\w*)", rest)
                    if m and not m.group(2).startswith("_"):
                        sig = "".join(lines[idx:idx + 8]) if m.group(1) == "func" else ""
                        lab = labels(strip_code(sig, {})) if m.group(1) == "func" else None
                        members.setdefault("(top level)", {}).setdefault(fname, set()).add(m.group(2) + (f"({lab})" if lab is not None and lab else ("()" if lab == "" else "")))
        depth += delta
        while stack and depth < stack[-1].depth:
            stack.pop()
        if opened and stack and stack[-1].kind == "extension":
            exts.setdefault(stack[-1].name, 0)
    return header_notes(text)


def record_member(path, fname, scope, mods, rest, lines, idx, is_public, non_public, spi, unavailable, members, exts):
    if spi or unavailable:
        return
    kind = scope.kind
    visible = False
    if kind == "protocol":
        visible = scope.public and not non_public
        # (a protocol's own members carry no access keyword)
        visible = True
    elif kind == "extension":
        visible = (is_public or scope.ext_public) and not non_public
    elif kind == "enum":
        visible = is_public or rest.startswith("case ")
    else:
        visible = is_public and not non_public
    if kind in ("class", "struct", "enum", "actor") and not scope.public:
        return
    if kind == "protocol" and not scope.public:
        return
    if not visible:
        return
    owner = scope.name
    bucket = members.setdefault(owner, set())
    m = re.match(r"(func)\s+(`[^`]+`|[A-Za-z_]\w*|[^\s(<]+)", rest)
    if m:
        name = m.group(2).strip("`")
        if name.startswith("_"):
            return
        sig = strip_code("".join(l.strip() + " " for l in lines[idx:idx + 14]), {})
        lab = labels(sig[sig.find(name):])
        bucket.add(f"{name}({lab or ''})" if lab else f"{name}()")
        return
    m = re.match(r"(init[?!]?)\s*[(<]", rest)
    if m:
        sig = strip_code("".join(l.strip() + " " for l in lines[idx:idx + 14]), {})
        lab = labels(sig[sig.find("init"):])
        bucket.add(f"init({lab or ''})")
        return
    m = re.match(r"(?:var|let)\s+(`[^`]+`|[A-Za-z_]\w*)", rest)
    if m:
        name = m.group(1).strip("`")
        if not name.startswith("_"):
            bucket.add(name)
        return
    m = re.match(r"subscript", rest)
    if m:
        bucket.add("subscript")
        return
    m = re.match(r"case\s+(.*)", rest)
    if m and kind == "enum":
        for part in re.split(r",(?![^(]*\))", m.group(1)):
            nm = re.match(r"\s*(`[^`]+`|[A-Za-z_]\w*)", part)
            if nm and not nm.group(1).startswith("_"):
                bucket.add(nm.group(1).strip("`"))
        return
    m = re.match(r"(?:static\s+)?typealias\s+(\w+)", rest)
    if m:
        bucket.add("typealias " + m.group(1))
        return
    m = re.match(r"(class|struct|enum|protocol|actor)\s+(\w+)", rest)
    # nested types are recorded through the type scan


def build():
    result = []
    for label, rel, what in MODULES:
        d = os.path.join(ROOT, "Packages", rel)
        types, members, exts, notes = {}, {}, {}, {}
        files = sorted(f for f in os.listdir(d) if f.endswith(".swift"))
        for f in files:
            n = scan_file(os.path.join(d, f), types, members, exts)
            if n:
                notes[f] = n
        result.append((label, rel, what, types, members, notes, files))
    return result


def render(result):
    out = []
    w = out.append
    w("<!-- SPDX-License-Identifier: BSD-2-Clause -->")
    w("<!-- GENERATED by tools/docs/api-coverage.py: do not edit. Regenerate with:")
    w("     python3 -I tools/docs/api-coverage.py > docs/API-COVERAGE.md -->")
    w("")
    w("# API coverage")
    w("")
    w("What Otorongo's public Swift API declares today, by type, scanned from the source. It tells a Cocoa")
    w("developer which classes and methods to expect; [COMING-FROM-COCOA](COMING-FROM-COCOA.md) says how they differ")
    w("from Apple's. A name here means the declaration exists, not that it behaves as Apple's does in every case.")
    w("")
    w("**How to read it.** A line scanner over `public` and `open` declarations (not the compiler's symbol graph):")
    w("`package`, internal and `@_spi` declarations and names starting with `_` are left out. Members are shown as")
    w("`name(label:label:)`; a property is its bare name. Members declared in extensions are folded into their type")
    w("(an extension in another file is listed under that type too). **Partial** means the type's source file")
    w("says, in its header comment, that something is not built, not there, unverified or not acted on; the sentences")
    w("are quoted in each module's \"Notes from the sources\" so you can judge them. The mark is per file, so it can")
    w("overstate for a small type that shares a file with a partial one. For what the missing pieces are, trust the quoted")
    w("sentence. Expected-but-absent names come from the \"In (10.2)\" column of")
    w("[FRAMEWORKS §1](design/FRAMEWORKS.md); the script decides, nobody lists them by hand.")
    w("")
    found_names = set()
    for label, rel, what, types, members, notes, files in result:
        found_names |= {n.split(".")[-1] for n in types}
    totals = []
    for label, rel, what, types, members, notes, files in result:
        totals.append((label, len(types), sum(len(v) for k, v in members.items() if k != "(top level)")))
    w("| Module | Public types | Public members |")
    w("|---|---:|---:|")
    for label, nt, nm in totals:
        w(f"| {label} | {nt} | {nm} |")
    w("")
    for label, rel, what, types, members, notes, files in result:
        w(f"## {label}")
        w("")
        w(f"{what}. Source: `Packages/{rel}`.")
        w("")
        w("| Type | Kind | Inherits / aliases | File | Members | Partial |")
        w("|---|---|---|---|---:|:---:|")
        for name in sorted(types):
            t = types[name]
            inh = t["inherits"].replace("|", "\\|")
            if len(inh) > 70:
                inh = inh[:67] + "..."
            ms = members.get(name, set())
            mark = "partial" if t["file"] in notes else ""
            w(f"| `{name}` | {t['kind']} | {('`' + inh + '`') if inh else ''} | {t['file']} | {len(ms)} | {mark} |")
        w("")
        if notes:
            w(f"### Notes from the sources ({label})")
            w("")
            for f in sorted(notes):
                w(f"- **{f}**")
                for s in notes[f]:
                    w(f"  - {s}")
            w("")
        w(f"### Members ({label})")
        w("")
        for name in sorted(types):
            ms = members.get(name, set())
            if not ms:
                continue
            w(f"**{name}**: " + ", ".join("`" + m + "`" for m in sorted(ms, key=str.lower)))
            w("")
        orphan = sorted(k for k in members if k not in types and k != "(top level)" and k.split(".")[-1] not in ALL_DECLARED)
        if orphan:
            w(f"Members of types declared outside this module (extensions): ")
            w("")
            for name in orphan:
                w(f"**{name}** (extension): " + ", ".join("`" + m + "`" for m in sorted(members[name], key=str.lower)))
                w("")
        top = members.get("(top level)")
        if top:
            items = sorted(set().union(*top.values()), key=str.lower)
            w("**Top-level functions and constants**: " + ", ".join("`" + m + "`" for m in items))
            w("")
    w("## Absences")
    w("")
    w("Names in the \"In (10.2)\" list of [FRAMEWORKS §1](design/FRAMEWORKS.md) that no module above declares as a public")
    w("type. Using one is a compile error, not a stub (FRAMEWORKS §1); nothing is faked.")
    w("")
    missing, present = [], []
    for alts in EXPECTED:
        if any(a in found_names for a in alts):
            present.append(alts[0])
        elif alts[0] in FROM_FOUNDATION:
            present.append(alts[0] + " (the toolchain's Foundation)")
        else:
            missing.append(alts[0] if len(alts) == 1 else " / ".join(alts))
    seen = set()
    missing = [m for m in missing if not (m in seen or seen.add(m))]
    for m in missing:
        w(f"- `{m}`")
    w("")
    w(f"{len(present)} of {len(present) + len(missing)} expected names were found.")
    w("")
    w("Also looked for, because a Mac developer reaches for them (later than 10.2, or not in that table):")
    w("")
    got = [n for n in ALSO_LOOKED_FOR if n in found_names]
    lack = [n for n in ALSO_LOOKED_FOR if n not in found_names]
    w("- present: " + (", ".join(f"`{n}`" for n in got) if got else "none"))
    w("- absent: " + ", ".join(f"`{n}`" for n in lack))
    w("")
    w("Things FRAMEWORKS §1 lists as out of scope (later than 10.2: Auto Layout, `NSStackView`, `NSCollectionView`,")
    w("`NSPopover`, `NSVisualEffectView`, bindings, storyboards, SwiftUI) are absent by design; some may exist anyway if an")
    w("application needed them, and appear above if so. A name missing from this file is not declared publicly, as far as a line scanner can tell.")
    w("")
    return "\n".join(out)


def main():
    text = render(build())
    if "--check" in sys.argv:
        path = os.path.join(ROOT, "docs", "API-COVERAGE.md")
        sys.exit(0 if os.path.exists(path) and open(path, encoding="utf-8").read() == text else 1)
    sys.stdout.write(text)


if __name__ == "__main__":
    main()
