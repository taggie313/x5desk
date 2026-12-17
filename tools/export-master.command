#!/bin/zsh
set -eu
cd "${0:A:h}"
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
edit=$(osascript -e 'POSIX path of (choose file with prompt "Choose this project’s saved edit to render from the original recordings")')
out="$PWD/master-$(date +%Y%m%d-%H%M%S).mp4"
/usr/bin/caffeinate -i /usr/bin/python3 render-multicam.py "$PWD" "$edit" "$out" --master
open -R "$out"
