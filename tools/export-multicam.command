#!/bin/zsh
set -eu
cd "${0:A:h}"
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
edit=$(osascript -e 'POSIX path of (choose file with prompt "Choose the saved multicam JSON edit for this project")')
out="$PWD/review-$(date +%Y%m%d-%H%M%S).mp4"
/usr/bin/python3 render-multicam.py "$PWD" "$edit" "$out"
open -R "$out"
