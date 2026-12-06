#!/bin/bash
# Screenshot of the Paraige window (debug build), to check a page visually.
#
#   tools/screenshot.sh PAGE THEME OUT.png [DB] [DELAY]
#   tools/screenshot.sh gallery:charts dark /tmp/charts.png /tmp/paraige-100k.db 4
#
# PAGE: home | cashflow[:YYYY-MM] | recap[:YYYY|all] | holdings[:YYYY|all] | owners | banks | bank:ID |
#   csv-editor:BANK[:FORMAT] | csv-wizard:BANK (sample file: PARAIGE_START_SAMPLE) |
#   admin-accounts | account:ID | categories | budgets | admin-assets | asset:ID | loans | loan:ID |
#   admin-loans | admin-loan:ID | accounts | assets[:TYPE] | transactions | categorization | settings | gallery[:table|charts|forms] (PARAIGE_START_PAGE).
# CLICKS (optional env): "x,y x,y t:text k:121" clicked in the window (tools/click.swift), text
# typed (t:…), a key pressed by its code (k:…, 121 = page down), the wheel scrolled (s:-40: down)
# or a double-click (d:x,y),
# before the capture.
# KEYRING=1 (optional env): let local.json use the system keyring (off by default).
# THEME: light | dark | system (written into DB first: use a synthetic database, never the real one).
# Needs the macOS "Screen Recording" permission for the terminal, and the window must stay in front
# (macOS pauses the rendering of a window that is not visible).
set -euo pipefail
PAGE=$1; THEME=$2; OUT=$3
DB=${4:-/tmp/paraige-100k.db}
DELAY=${5:-3}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WINID="$ROOT/target/winid"
# Rebuilt when the Swift source is newer than the binary.
[ "$WINID" -nt "$ROOT/tools/winid.swift" ] || swiftc -O "$ROOT/tools/winid.swift" -o "$WINID"
# A database not created yet (first launch test), or encrypted (RUST/30: sqlite3 cannot read it),
# keeps its theme.
if [ -s "$DB" ] && head -c 15 "$DB" | grep -q "SQLite format 3"; then
  sqlite3 "$DB" "INSERT INTO setting(key,value) VALUES('ui.theme','$THEME') ON CONFLICT(key) DO UPDATE SET value=excluded.value;"
fi
# local.json next to the test database: the real data folder is never read nor moved. Its keys
# stay in clear (PARAIGE_NO_KEYRING): synthetic data does not go to the system keyring, unless
# KEYRING=1 (to check the keyring itself).
NO_KEYRING=(PARAIGE_NO_KEYRING=1)
[ "${KEYRING:-0}" = 1 ] && NO_KEYRING=()
env ${NO_KEYRING[@]+"${NO_KEYRING[@]}"} PARAIGE_NO_FETCH=1 PARAIGE_DB_PATH="$DB" \
  PARAIGE_LOCAL_CONFIG="$(dirname "$DB")/local.json" \
  PARAIGE_START_PAGE=$PAGE "$ROOT/target/debug/paraige" >/dev/null 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true' EXIT
ID=""
for _ in $(seq 1 100); do
  # The window of the process launched above (not another running Paraige).
  ID=$("$WINID" "$PID" | head -1 | cut -d' ' -f1)
  [ -n "$ID" ] && break
  python3 -c "import time; time.sleep(0.1)"
done
[ -n "$ID" ] || { echo "Paraige window not found" >&2; exit 1; }
python3 -c "import time, sys; time.sleep(float(sys.argv[1]))" "$DELAY"
# CLICKS="x,y x,y": clicks inside the window (points from its top-left corner), 1.5 s apart.
if [ -n "${CLICKS:-}" ]; then
  CLICK="$ROOT/target/click"
  [ "$CLICK" -nt "$ROOT/tools/click.swift" ] || swiftc -O "$ROOT/tools/click.swift" -o "$CLICK"
  SCROLL="$ROOT/target/scroll"
  [ "$SCROLL" -nt "$ROOT/tools/scroll.swift" ] || swiftc -O "$ROOT/tools/scroll.swift" -o "$SCROLL"
  for xy in $CLICKS; do
    # Read again each time: the window may have changed (unlock screen, then main window).
    read -r _ WX WY _ _ <<<"$("$WINID" "$PID" | head -1)"
    case "$xy" in
      # "t:text" types text (no spaces) in the focused field.
      t:*) osascript -e "tell application \"System Events\" to keystroke \"${xy#t:}\"" ;;
      # "k:CODE" presses a key by its code (121: page down, 116: page up).
      k:*) osascript -e "tell application \"System Events\" to key code ${xy#k:}" ;;
      # "s:LINES" scrolls the wheel over the middle of the window (negative: down).
      s:*) "$SCROLL" $((WX + 800)) $((WY + 500)) "${xy#s:}" ;;
      # "d:x,y" double-clicks.
      d:*) xy=${xy#d:}; "$CLICK" $((WX + ${xy%,*})) $((WY + ${xy#*,})) 2 ;;
      *) "$CLICK" $((WX + ${xy%,*})) $((WY + ${xy#*,})) ;;
    esac
    python3 -c "import time; time.sleep(1.5)"
  done
fi
# The window may have changed (unlock screen replaced by the main window).
ID=$("$WINID" "$PID" | head -1 | cut -d' ' -f1)
screencapture -x -o -l "$ID" "$OUT"
echo "$OUT"
