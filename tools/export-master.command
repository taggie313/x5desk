#!/bin/zsh
set -eu
cd "${0:A:h}"
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
edit=$(osascript -e 'POSIX path of (choose file with prompt "Choose this project’s saved edit")')
choice=$(osascript -e 'choose from list {"H.264 MP4", "HEVC Main 10 MP4", "ProRes 422 HQ MOV", "PNG sequence without audio"} with prompt "Choose a 4K export format" default items {"H.264 MP4"}')
ext=.mp4
case "$choice" in
  H.264*) codec=h264 ;;
  HEVC*) codec=hevc10 ;;
  ProRes*) codec=prores; ext=.mov ;;
  PNG*) codec=png; ext="" ;;
  *) exit 0 ;;
esac
out="$PWD/master-$(date +%Y%m%d-%H%M%S)$ext"
/usr/bin/caffeinate -i /usr/bin/python3 render-multicam.py "$PWD" "$edit" "$out" --master --codec "$codec"
open -R "$out"
