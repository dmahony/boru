#!/bin/sh
# Stop only the PIDs this run recorded. Never pkill by name.
set -u
RUN=/media/4TBA/boru-build/brt065-run-t62a3aa51
for name in driver xvfb; do
  pidfile="$RUN/$name.pid"
  [ -f "$pidfile" ] || continue
  pid=$(cat "$pidfile")
  case "$pid" in
    ''|*[!0-9]*) echo "skip $name: bad pid '$pid'"; continue ;;
  esac
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null && echo "stopped $name pid $pid"
  else
    echo "$name pid $pid already gone"
  fi
done
sleep 1
echo "listeners after stop:"
ss -ltn | grep -E ":4981 |:4984 " || echo "  port pair 4981/4984 closed"
[ -e /tmp/.X107-lock ] && echo "  X display :107 lock still present" || echo "  X display :107 closed"
