#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Fetch the Guidebook Gallery Mac OS X 10.2 reference screenshots
# (docs/REFERENCE-SCREENS.md) into a local cache, never into the repo.
# The images are Apple's software as shown on guidebookgallery.org: references
# only, never committed, shipped or traced (REFERENCE-SCREENS §3).
#
#   tools/fetch-references.sh            fetch what is missing, then write the manifest
#   tools/fetch-references.sh --manifest rewrite the manifest from the cache only
#
# OTO_REF_CACHE [~/.cache/otorongo/reference/macosx102]
#
# Polite: a generic user agent, one request per second, and nothing fetched
# twice. Every file must be a PNG (checked by signature) or it is discarded.
set -eu

BASE=https://guidebookgallery.org/
CACHE=${OTO_REF_CACHE:-$HOME/.cache/otorongo/reference/macosx102}
HERE=$(cd "$(dirname "$0")/.." && pwd)
REPO_MANIFEST=$HERE/refcheck/references.tsv
UA="Mozilla/5.0 (compatible; reference-fetcher)"

# ref-id  path (relative to BASE). Multi-view images list each view.
# The installer's shots are AbyssBSD's installer's references, not Otorongo's
# (REFERENCE-SCREENS §4.6); copying-* also gives the progress bar.
LIST='
empty            pics/gui/desktop/empty/macosx102.png
full             pics/gui/desktop/full/macosx102.png
texteditor       pics/gui/applications/office/texteditor/macosx102.png
calculator-1     pics/gui/applications/office/calculator/macosx102-1-1.png
calculator-2     pics/gui/applications/office/calculator/macosx102-1-2.png
calculator-3     pics/gui/applications/office/calculator/macosx102-1-3.png
clock-1          pics/gui/applications/office/clock/macosx102-1-1.png
clock-2          pics/gui/applications/office/clock/macosx102-1-2.png
addressbook-1    pics/gui/applications/office/addressbook/macosx102-1-1.png
addressbook-2    pics/gui/applications/office/addressbook/macosx102-1-2.png
mediaplayer      pics/gui/applications/multimedia/mediaplayer/macosx102.png
volume           pics/gui/applications/multimedia/volume/macosx102.png
browser          pics/gui/applications/internet/browser/macosx102.png
mail-1           pics/gui/applications/internet/mail/macosx102-1-1.png
mail-2           pics/gui/applications/internet/mail/macosx102-1-2.png
keyboardmap      pics/gui/applications/accessibility/keyboardmap/macosx102.png
menu-1           pics/gui/settings/menu/macosx102-1-1.png
menu-2           pics/gui/settings/menu/macosx102-1-2.png
appearance-1     pics/gui/settings/appearance/macosx102-1-1.png
appearance-2     pics/gui/settings/appearance/macosx102-2-1.png
display-1        pics/gui/settings/display/macosx102-1-1.png
display-2        pics/gui/settings/display/macosx102-1-2.png
screensaver-1    pics/gui/settings/screensaver/macosx102-1-1.png
screensaver-2    pics/gui/settings/screensaver/macosx102-1-2.png
screensaver-3    pics/gui/settings/screensaver/macosx102-1-3.png
keyboard-1       pics/gui/settings/keyboard/macosx102-1-1.png
keyboard-2       pics/gui/settings/keyboard/macosx102-1-2.png
mouse            pics/gui/settings/mouse/macosx102.png
timedate-1       pics/gui/settings/timedate/macosx102-1-1.png
timedate-2       pics/gui/settings/timedate/macosx102-1-2.png
timedate-3       pics/gui/settings/timedate/macosx102-1-3.png
timedate-4       pics/gui/settings/timedate/macosx102-1-4.png
international-1  pics/gui/settings/international/macosx102-1-1.png
international-2  pics/gui/settings/international/macosx102-1-2.png
international-3  pics/gui/settings/international/macosx102-1-3.png
international-4  pics/gui/settings/international/macosx102-1-4.png
international-5  pics/gui/settings/international/macosx102-1-5.png
accessibility-1  pics/gui/settings/accessibility/macosx102-1-1.png
accessibility-2  pics/gui/settings/accessibility/macosx102-1-2.png
accessibility-3  pics/gui/settings/accessibility/macosx102-1-3.png
accessibility-4  pics/gui/settings/accessibility/macosx102-1-4.png
power-1          pics/gui/settings/power/macosx102-1-1.png
power-2          pics/gui/settings/power/macosx102-1-2.png
applicationmanager-1 pics/gui/system/managers/applicationmanager/macosx102-1-1.png
applicationmanager-2 pics/gui/system/managers/applicationmanager/macosx102-1-2.png
filemanager-1    pics/gui/system/managers/filemanager/macosx102-1-1.png
filemanager-2    pics/gui/system/managers/filemanager/macosx102-1-2.png
filemanager-3    pics/gui/system/managers/filemanager/macosx102-1-3.png
filemanager-4    pics/gui/system/managers/filemanager/macosx102-1-4.png
filemanager-5    pics/gui/system/managers/filemanager/macosx102-1-5.png
filemanager-6    pics/gui/system/managers/filemanager/macosx102-1-6.png
filemanager-7    pics/gui/system/managers/filemanager/macosx102-1-7.png
tasks-1          pics/gui/system/managers/tasks/macosx102-1-1.png
tasks-2          pics/gui/system/managers/tasks/macosx102-1-2.png
tasks-3          pics/gui/system/managers/tasks/macosx102-1-3.png
help             pics/gui/system/features/help/macosx102.png
search-1         pics/gui/system/features/search/macosx102-1-1.png
search-2         pics/gui/system/features/search/macosx102-2-1.png
trashcan         pics/gui/system/features/trashcan/macosx102.png
commandprompt    pics/gui/system/utilities/commandprompt/macosx102.png
splash1-1        pics/gui/startupshutdown/splash/macosx102-1-1.png
splash1-2        pics/gui/startupshutdown/splash/macosx102-1-2.png
splash2-1        pics/gui/startupshutdown/splash/macosx102-2-1.png
splash2-2        pics/gui/startupshutdown/splash/macosx102-2-2.png
splash2-3        pics/gui/startupshutdown/splash/macosx102-2-3.png
splash2-4        pics/gui/startupshutdown/splash/macosx102-2-4.png
splash2-5        pics/gui/startupshutdown/splash/macosx102-2-5.png
splash2-6        pics/gui/startupshutdown/splash/macosx102-2-6.png
splash2-7        pics/gui/startupshutdown/splash/macosx102-2-7.png
splash2-8        pics/gui/startupshutdown/splash/macosx102-2-8.png
splash2-9        pics/gui/startupshutdown/splash/macosx102-2-9.png
splash2-10       pics/gui/startupshutdown/splash/macosx102-2-10.png
splash2-11       pics/gui/startupshutdown/splash/macosx102-2-11.png
splash2-12       pics/gui/startupshutdown/splash/macosx102-2-12.png
splash2-13       pics/gui/startupshutdown/splash/macosx102-2-13.png
splash2-14       pics/gui/startupshutdown/splash/macosx102-2-14.png
splash2-15       pics/gui/startupshutdown/splash/macosx102-2-15.png
splash2-16       pics/gui/startupshutdown/splash/macosx102-2-16.png
splash2-17       pics/gui/startupshutdown/splash/macosx102-2-17.png
login-1          pics/gui/startupshutdown/login/macosx102-1-1.png
login-2          pics/gui/startupshutdown/login/macosx102-1-2.png
login-3          pics/gui/startupshutdown/login/macosx102-1-3.png
logout           pics/gui/startupshutdown/logout/macosx102.png
shutdownwindow-1 pics/gui/startupshutdown/shutdownwindow/macosx102-1-1.png
shutdownwindow-2 pics/gui/startupshutdown/shutdownwindow/macosx102-2-1.png
shuttingdown     pics/gui/startupshutdown/shuttingdown/macosx102.png
welcome          pics/gui/installation/welcome/macosx102.png
licence-1        pics/gui/installation/licence/macosx102-1-1.png
licence-2        pics/gui/installation/licence/macosx102-1-2.png
licence-3        pics/gui/installation/licence/macosx102-1-3.png
complete         pics/gui/installation/complete/macosx102.png
copying-1        pics/gui/installation/copying/macosx102-1-1.png
copying-2        pics/gui/installation/copying/macosx102-1-2.png
copying-3        pics/gui/installation/copying/macosx102-1-3.png
copying-4        pics/gui/installation/copying/macosx102-1-4.png
copying-5        pics/gui/installation/copying/macosx102-1-5.png
copying-6        pics/gui/installation/copying/macosx102-1-6.png
aboutgui         pics/gui/interface/dialogs/aboutgui/macosx102.png
aboutapplication pics/gui/interface/dialogs/aboutapplication/macosx102.png
font-1           pics/gui/interface/dialogs/font/macosx102-1-1.png
font-2           pics/gui/interface/dialogs/font/macosx102-1-2.png
openfile         pics/gui/interface/dialogs/openfile/macosx102.png
'

sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else sha256 -q "$1"; fi; }
size_of() { wc -c < "$1" | tr -d ' '; }
# PNG width/height from the IHDR chunk (bytes 16..23, big-endian).
be32() { od -An -tu1 -j "$2" -N4 "$1" | awk '{print (($1*256+$2)*256+$3)*256+$4}'; }
is_png() { [ "$(od -An -tx1 -N8 "$1" | tr -d ' \n')" = "89504e470d0a1a0a" ]; }
get() {  # url dest
    if command -v curl >/dev/null 2>&1; then
        curl -fsS -A "$UA" -o "$2" "$1"
    else
        fetch -q --user-agent="$UA" -o "$2" "$1"
    fi
}

mkdir -p "$CACHE"

if [ "${1:-}" != "--manifest" ]; then
    fetched=0
    echo "$LIST" | while read -r id path; do
        [ -n "$id" ] || continue
        f=$CACHE/$id.png
        [ -s "$f" ] && continue
        if get "$BASE$path" "$f.part"; then
            if is_png "$f.part"; then mv "$f.part" "$f"; echo "fetched $id"
            else rm -f "$f.part"; echo "not a PNG, discarded: $id" >&2; fi
        else
            rm -f "$f.part"; echo "missing: $id ($BASE$path)" >&2
        fi
        sleep 1
    done
fi

# Manifest: one line per cached reference.
out=$CACHE/references.tsv
{
    printf 'ref-id\turl\tsha256\tbytes\twidth\theight\tfetched\n'
    echo "$LIST" | while read -r id path; do
        [ -n "$id" ] || continue
        f=$CACHE/$id.png
        [ -s "$f" ] || continue
        if date -r "$f" +%Y-%m-%d >/dev/null 2>&1; then d=$(date -r "$f" +%Y-%m-%d); else d=$(date +%Y-%m-%d); fi
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$BASE$path" "$(sha256_of "$f")" "$(size_of "$f")" \
            "$(be32 "$f" 16)" "$(be32 "$f" 20)" "$d"
    done
} > "$out"
mkdir -p "$(dirname "$REPO_MANIFEST")"
cp "$out" "$REPO_MANIFEST"
echo "manifest: $(($(wc -l < "$out") - 1)) references -> $out (copied to refcheck/references.tsv)"
