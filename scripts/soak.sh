#!/usr/bin/env bash
# Show, type through the main modes and hide the real launcher many times in
# a headless compositor, sampling its memory, to catch leaks and warnings.
#
#   scripts/soak.sh [CYCLES] [STEP_MS]     (defaults: 150 cycles, 40 ms)
#
# Prints the resident memory over the run; it should level off after the
# first cycles. Needs mutter and dbus-run-session. Runs with temporary XDG
# directories, so nothing of your own is touched.
set -euo pipefail
cycles=${1:-150}
step_ms=${2:-40}
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
for tool in mutter dbus-run-session; do
    command -v "$tool" >/dev/null || { echo "missing: $tool" >&2; exit 2; }
done
export CARGO_TARGET_DIR="$repo/target/soak"
cargo build --quiet --release --features ui-test
bin="$CARGO_TARGET_DIR/release/poppi_launcher"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
home="$work/home"
mkdir -p "$work/config/poppi_launcher" "$work/state" "$work/cache" "$home/Documents"
for i in $(seq 1 300); do touch "$home/Documents/file-$i.txt"; done
printf '[files]\nroots = ["%s"]\n' "$home" > "$work/config/poppi_launcher/config.toml"

cycle='<show>|f|fi|fir|fire|2+2*3|5 km in miles|f file|f file-1|sw|clip|:hea|<down:5>|:smile|zzqq|ssh|kill |md5 hello|#4a9eff|<down:3>|<up>|time|<hide>'
per_cycle=23
steps=""
for _ in $(seq 1 "$cycles"); do steps="${steps:+$steps|}$cycle"; done
total=$((cycles * per_cycle))
limit=$((total * step_ms * 2 / 1000 + 30))

cat > "$work/session.sh" <<SESSION
#!/usr/bin/env bash
mutter --headless --wayland --no-x11 --virtual-monitor 1280x900 \
    --wayland-display poppi-soak >"$work/mutter.log" 2>&1 &
compositor=\$!
sleep 2
WAYLAND_DISPLAY=poppi-soak DISPLAY= GTK_A11Y=none HOME="$home" \
XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state" XDG_CACHE_HOME="$work/cache" \
XDG_DATA_HOME="$work/data" \
POPPI_UI_SCRIPT='$steps' POPPI_UI_STEP_MS=$step_ms \
    "$bin" >"$work/ui.log" 2>&1 &
app=\$!
end=\$((SECONDS + $limit))
while kill -0 \$app 2>/dev/null && [ \$SECONDS -lt \$end ]; do
    grep VmRSS /proc/\$app/status 2>/dev/null | awk '{print \$2}' >> "$work/rss.log"
    sleep 2
done
kill \$app \$compositor 2>/dev/null || true
SESSION
chmod +x "$work/session.sh"
dbus-run-session -- "$work/session.sh" >/dev/null 2>&1 || true

done_steps=$(grep -c '^UI-TEST step=' "$work/ui.log" || true)
echo "steps: $done_steps of $total"
awk '{a[NR]=$1} END {
    if (NR == 0) { print "no memory samples"; exit }
    printf "resident memory (MB) over the run:";
    for (i = 1; i <= NR; i += int(NR / 10) + 1) printf " %.0f", a[i] / 1024;
    printf " ... %.0f\n", a[NR] / 1024 }' "$work/rss.log"
warnings=$(grep -vc '^UI-TEST' "$work/ui.log" || true)
echo "other output lines (warnings): $warnings"
grep -v '^UI-TEST' "$work/ui.log" | sort | uniq -c | sort -rn | head -5 || true
[ "$done_steps" -gt 0 ] && [ "$warnings" -eq 0 ]
