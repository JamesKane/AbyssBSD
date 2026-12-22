#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 S3: the login window in a real (headless) session. loginwindow runs oto-greeter before it starts
# the session; the smoke chooses the person with Return, types a wrong password (the session must not
# start), then the right one (it must), using the greeter's fake authenticator so no PAM or account is needed.
#   OTO_GREETER_PASSWORD=SECRET   asks the system's PAM instead (the service the port installs, `otorongo`): the person is
#                                 the user running the smoke, SECRET their password (D8: the login window on a real stack)
#
#   tools/smoke/greeter.sh [tree]   (build the shell, windowserver and services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-greet-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
GR=$(oto_product otorongo-shell oto-greeter)
WS=$(oto_product otorongo-windowserver WindowServer)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
VP=$(oto_product otorongo-windowserver oto-vpointer)
me=$(id -un)
pw=open-sesame; auth="--fake-auth $me:open-sesame"
if [ -n "${OTO_GREETER_PASSWORD:-}" ]; then pw=$OTO_GREETER_PASSWORD; auth=; fi
E="XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0"
mkfifo "$R/keys"
env XDG_RUNTIME_DIR=$R HOME=$H "$LW" --headless --windowserver "$WS" --no-bootstrapd \
    --greeter "$GR" $auth --user "$me=Smoke Tester" --computer "Smoke Mac" -- --relogin >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
env $E "$VK" <"$R/keys" >"$R/vk.out" 2>&1 &
exec 3>"$R/keys"
sleep ${OTO_SMOKE_WAIT:-3}
ok=1
grep -q "greeter started" "$R/lw.log" || { echo "the greeter did not start"; ok=0; }
# A click in the panel's heading gives it the keyboard.
{ printf 'm 512 330\np\nr\n'; sleep 0.5; } | env $E "$VP" 1024 768 >/dev/null 2>&1
# Return chooses the person; a wrong password then Return: refused.
{ sleep 0.5; echo "k 28"; sleep 1; echo "t wrong"; sleep 0.3; echo "k 28"; sleep 3; } >&3
grep -q "logged in" "$R/lw.log" && { echo "a wrong password logged in"; ok=0; }
kill -0 $lw 2>/dev/null || { echo "loginwindow ended after a wrong password"; ok=0; }
# Select-all is not assumed: the field was cleared by the refusal, so the right password goes in whole.
{ echo "t $pw"; sleep 0.3; echo "k 28"; sleep 3; } >&3
grep -q "$me logged in" "$R/lw.log" || { echo "the right password did not log in"; ok=0; }
grep -q "session is up" "$R/lw.log" || { echo "the session did not start"; ok=0; }
exec 3>&-
# When the session goes, the login window comes back, in the same process; and a stop still ends it.
pkill -P $lw WindowServer; i=0
while [ $i -lt 40 ] && [ "$(grep -c "greeter started" "$R/lw.log")" -lt 2 ]; do sleep 0.2; i=$((i + 1)); done
[ "$(grep -c "greeter started" "$R/lw.log")" -eq 2 ] && kill -0 $lw 2>/dev/null || { echo "the login window did not come back"; ok=0; }
# The greeter first: loginwindow waits for its answer, and a killed loginwindow would leave it behind.
gr=$(pgrep -P $lw); kill $lw 2>/dev/null; wait $lw 2>/dev/null; [ -z "$gr" ] || kill $gr 2>/dev/null
if [ $ok = 1 ]; then echo "greeter: ok"; exit 0; fi
echo "greeter: failed"; tail -8 "$R/lw.log" "$R/vk.out" 2>/dev/null; exit 1
