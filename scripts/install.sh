#!/bin/sh
# Install a packaged build as a hidden, per-user launchd service.
# Never opens the panel or changes keyboard shortcuts/Accessibility grants.
set -eu
binary=${1:?usage: install.sh BINARY}
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
app="/Applications/Clipglass.app"
staging="/Applications/Clipglass-staging-$$.app"
label=com.moritz.clip
domain="gui/$(id -u)"
plist="$HOME/Library/LaunchAgents/$label.plist"
if [ ! -w /Applications ]; then
    echo "Write access to /Applications is required to install Clipglass." >&2
    exit 1
fi
mkdir -p "$HOME/Applications" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs/Clip"
umask 077
touch "$HOME/Library/Logs/Clip/stdout.log" "$HOME/Library/Logs/Clip/stderr.log"
chmod 600 "$HOME/Library/Logs/Clip/"*.log
sh "$root/scripts/package.sh" "$binary" "$staging"
if launchctl print "$domain/$label" >/dev/null 2>&1; then
    launchctl bootout "$domain/$label"
fi
if [ -e "$app" ]; then
    mv "$app" "$HOME/Applications/Clipglass-backup-$(date +%Y%m%d-%H%M%S)-$$.app"
fi
mv "$staging" "$app"
if [ -e "$HOME/Applications/Clip.app" ]; then
    mv "$HOME/Applications/Clip.app" "$HOME/Applications/Clip-backup-$(date +%Y%m%d-%H%M%S)-$$.app"
fi
python3 - "$plist" "$app/Contents/MacOS/clip" "$HOME/Library/Logs/Clip" <<'PY'
import plistlib
import sys
path, binary, logs = sys.argv[1:]
with open(path, 'wb') as out:
    plistlib.dump({
        'Label': 'com.moritz.clip',
        'ProgramArguments': [binary],
        'RunAtLoad': True,
        'KeepAlive': True,
        'ThrottleInterval': 10,
        'ProcessType': 'Interactive',
        'LimitLoadToSessionType': 'Aqua',
        'StandardOutPath': logs + '/stdout.log',
        'StandardErrorPath': logs + '/stderr.log',
        'EnvironmentVariables': {'RUST_BACKTRACE': '1', 'HOME': __import__('os').environ['HOME']},
    }, out)
PY
plutil -lint "$plist"
# launchd can briefly reject a replacement job while finishing its bootout.
# Retry this one label for a bounded interval, without touching other services.
python3 - "$domain" "$plist" <<'PY'
import subprocess
import sys
import time
for attempt in range(40):
    result = subprocess.run(["launchctl", "bootstrap", *sys.argv[1:]], capture_output=True, text=True)
    if result.returncode == 0:
        break
    if attempt == 39:
        sys.stderr.write(result.stderr)
        raise SystemExit(result.returncode)
    time.sleep(0.1)
PY
launchctl print "$domain/$label"
