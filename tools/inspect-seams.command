#!/bin/zsh
set -eu
cd "${0:A:h}"
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
if (( $# == 0 )); then
  files=$(osascript <<'APPLESCRIPT'
set choices to choose file with prompt "Select original dual-track X6 INSV clips" with multiple selections allowed
set names to {}
repeat with itemRef in choices
    set end of names to POSIX path of itemRef
end repeat
set AppleScript's text item delimiters to linefeed
return names as text
APPLESCRIPT
)
  set -- "${(@f)files}"
fi
dir=$(mktemp -d "$PWD/inspection-XXXXXX")
echo "Results in $dir"
for clip in "$@"; do print -r -- "${clip:t}"; done > "$dir/input-order.txt"
# Paths and filenames stay separate from the shareable measurements.
/usr/bin/python3 benchmark-seam.py --binary ./seam_maps --diagnostics --samples "${SAMPLES:-16}" --output "$dir/frames.csv" "$@"
/usr/bin/python3 seam-report.py "$dir/frames.csv" "$dir/report.html"
if [[ -z "${NO_OPEN:-}" ]]; then open "$dir/report.html"; fi
