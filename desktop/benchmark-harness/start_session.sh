#!/bin/sh
# Start a task-owned Xvfb + tauri-driver pair for the BRT-065 continuation probe.
# Only touches this run's own display (:107) and ports (4981/4984).
set -eu
RUN=/media/4TBA/boru-build/brt065-run-t62a3aa51
DISPLAY_NUM=:107
DRIVER_PORT=4981
NATIVE_PORT=4984

if [ -e /tmp/.X${DISPLAY_NUM#:}-lock ]; then
  echo "refusing: display $DISPLAY_NUM already has a lock file" >&2
  exit 1
fi
if ss -ltn | grep -q ":${DRIVER_PORT} "; then
  echo "refusing: port $DRIVER_PORT already listening" >&2
  exit 1
fi
if ss -ltn | grep -q ":${NATIVE_PORT} "; then
  echo "refusing: port $NATIVE_PORT already listening" >&2
  exit 1
fi

mkdir -p "$RUN/home" "$RUN/config" "$RUN/data" "$RUN/cache" "$RUN/state" "$RUN/runtime"
chmod 700 "$RUN/runtime"

Xvfb "$DISPLAY_NUM" -screen 0 1440x1000x24 -nolisten tcp > "$RUN/xvfb.log" 2>&1 &
echo $! > "$RUN/xvfb.pid"
sleep 1

export DISPLAY="$DISPLAY_NUM"
export HOME="$RUN/home"
export XDG_CONFIG_HOME="$RUN/config"
export XDG_DATA_HOME="$RUN/data"
export XDG_CACHE_HOME="$RUN/cache"
export XDG_STATE_HOME="$RUN/state"
export XDG_RUNTIME_DIR="$RUN/runtime"

dbus-run-session -- bash -c "
  dbus-update-activation-environment DISPLAY HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME XDG_RUNTIME_DIR
  exec tauri-driver --native-driver /usr/bin/WebKitWebDriver --port $DRIVER_PORT --native-port $NATIVE_PORT
" > "$RUN/driver.log" 2>&1 &
echo $! > "$RUN/driver.pid"

for _ in 1 2 3 4 5 6 7 8 9 10; do
  if ss -ltn | grep -q ":${DRIVER_PORT} "; then
    echo "started: display=$DISPLAY_NUM driver=$DRIVER_PORT native=$NATIVE_PORT xvfb_pid=$(cat "$RUN/xvfb.pid") driver_pid=$(cat "$RUN/driver.pid")"
    exit 0
  fi
  sleep 0.5
done
echo "driver did not start listening on $DRIVER_PORT; see $RUN/driver.log" >&2
exit 1
