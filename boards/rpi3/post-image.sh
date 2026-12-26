#!/bin/bash
# Buildroot post-image: audits the build before its images can be served, and
# puts the firmware's configuration beside them. Argument: the images directory.
set -euo pipefail
images=$1
board_dir=$(cd "$(dirname "$0")" && pwd)
"$board_dir/audit.sh" "$(dirname "$images")"
install -m 0644 "$board_dir/config.txt" "$images/config.txt"
