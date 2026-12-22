#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# ff.sh: Firefox in the live session on the Radeon, a WebGL page; then a chip reset under it
L=/var/log/otorongo_session.log; U="env XDG_RUNTIME_DIR=/var/run/user/1001 WAYLAND_DISPLAY=/var/run/user/1001/otorongo/wayland-0 HOME=/var/home/live MOZ_ENABLE_WAYLAND=1 PATH=/bin:/usr/bin:/usr/local/bin"
service otorongo_session onestatus >/dev/null 2>&1 || { service otorongo_session onestart >/dev/null; sleep 8; }
cat > /tmp/gl.html <<'H'
<title>start</title><canvas id=c width=800 height=600></canvas><script>
const g=c.getContext('webgl');let n=0,t0=performance.now(),lost=0;
c.addEventListener('webglcontextlost',e=>{e.preventDefault();lost++});
const r=g&&g.getExtension('WEBGL_debug_renderer_info');const name=g?g.getParameter(r?r.UNMASKED_RENDERER_WEBGL:g.RENDERER):'no webgl';
function f(){n++;if(g){g.clearColor(Math.random(),.4,.6,1);g.clear(g.COLOR_BUFFER_BIT)}
const s=(performance.now()-t0)/1000;if(n%60==0){document.title=`fps ${(n/s).toFixed(1)} lost ${lost} ${name}`;fetch('http://127.0.0.1:8099/'+encodeURIComponent(document.title)).catch(()=>{})}requestAnimationFrame(f)}f()</script>
H
rm -f /tmp/ff.req; (while :; do printf 'HTTP/1.0 204 No Content\r\nAccess-Control-Allow-Origin: *\r\n\r\n' | nc -l -w 1 127.0.0.1 8099 2>/dev/null | head -1 >> /tmp/ff.req; done) & S=$!
rm -rf /tmp/ffp; mkdir /tmp/ffp; chown live /tmp/ffp
su -m live -c "$U firefox --no-remote --profile /tmp/ffp file:///tmp/gl.html > /tmp/ff.log 2>&1 &"
sleep ${1:-22}; echo "processes: $(pgrep -f lib/firefox | wc -l)"; tail -1 /tmp/ff.req; n=$(wc -c < $L)
sysctl dev.drmn.0.chip_reset=1 >/dev/null; sleep 9
echo "after the reset: processes: $(pgrep -f lib/firefox | wc -l)"; tail -2 /tmp/ff.req; tail -c +$((n+1)) $L | tail -4
echo "-- firefox"; tail -8 /tmp/ff.log | cut -c1-200; kill $S
