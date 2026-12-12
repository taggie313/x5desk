#!/bin/sh
set -eu
umask 077
cd "$(dirname "$0")"
echo "X4 compatibility checks for Tom"
echo "Close other camera apps. Leave the camera idle."
echo "Return   Read-only compatibility report (start here)"
echo "P        Also count preview packets for five seconds"
echo "PHOTO    Also request ONE photo and leave it on the card"
echo "Q        Quit"
printf "Choice: "
read -r choice
case "$choice" in
  '') flag=--read ;;
  P|p) flag=--preview ;;
  PHOTO) flag=--photo ;;
  *) exit 0 ;;
esac
mkdir -p Reports
cd Reports
echo "Connect the camera with a data cable now. Choose USB Android control if offered."
if /usr/bin/caffeinate -di ../x4check "$flag"; then
  echo "Checks complete."
else
  echo "Some checks did not finish. A partial report is useful too."
fi
echo "Look in the Reports folder next to the launcher for X4-report-*.jsonl."
printf "Press Return to close. "
read -r done
