#!/bin/sh
# Stop only the processes this run started for display :107 / ports 4981:4984.
# Never pkill by name: match the exact port pair / display in the command line.
set -u
RUN=/media/4TBA/boru-build/brt065-run-t62a3aa51

# Kill the recorded wrapper first (may be dbus-run-session), then the actual
# driver processes by exact port binding, then Xvfb.
if [ -f "$RUN/driver.pid" ]; then
  pid=$(cat "$RUN/driver.pid")
  case "$pid" in
    ''|*[!0-9]*) echo "skip driver wrapper: bad pid '$pid'" ;;
    *) kill "$pid" 2>/dev/null && echo "stopped driver wrapper pid $pid" ;;
  esac
fi

for pid in $(ps -eo pid=,cmd= | grep -E 'tauri-driver .*--port 4981 --native-port 4984|WebKitWebDriver --port=4984 ' | grep -v grep | awk '{print $1}'); do
  kill "$pid" 2>/dev/null && echo "stopped driver process pid $pid"
done

if [ -f "$RUN/xvfb.pid" ]; then
  pid=$(cat "$RUN/xvfb.pid")
  case "$pid" in
    ''|*[!0-9]*) echo "skip xvfb: bad pid '$pid'" ;;
    *) kill "$pid" 2>/dev/null && echo "stopped xvfb pid $pid" ;;
  esac
fi

sleep 1
echo "listeners after stop:"
ss -ltn | grep -E ":4981 |:4984 " || echo "  port pair 4981/4984 closed"
[ -e /tmp/.X107-lock ] && echo "  X display :107 lock still present" || echo "  X display :107 closed"
