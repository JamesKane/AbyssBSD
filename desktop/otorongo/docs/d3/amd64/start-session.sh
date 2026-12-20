#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# usage: start-session.sh [VAR=value ...]  (as root; the rc script's command line, with extra environment)
uid=$(id -u oto)
mkdir -p /var/run/user/$uid; chown oto /var/run/user/$uid; chmod 700 /var/run/user/$uid
: > /var/log/otorongo_session.log; chown oto /var/log/otorongo_session.log
touch /var/run/otorongo_session.pid; chown oto /var/run/otorongo_session.pid
daemon -f -u oto -p /var/run/otorongo_session.pid -o /var/log/otorongo_session.log -T otorongo_session \
  /usr/bin/env HOME=/home/oto USER=oto LOGNAME=oto XDG_RUNTIME_DIR=/var/run/user/$uid LIBSEAT_BACKEND=seatd \
  PATH=/usr/local/bin:/usr/bin:/bin OTO_AUTOLOGIN=1 "$@" /usr/local/bin/otorongo-session
