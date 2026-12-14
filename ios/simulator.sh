#!/usr/bin/env bash
# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Prints the UDID of an available iPhone simulator on the newest iOS runtime.
set -euo pipefail
xcrun simctl list devices available --json | python3 -c '
import json, re, sys
devices = json.load(sys.stdin)["devices"]
def version(runtime):
    m = re.search(r"\.iOS-(\d+)-(\d+)", runtime)
    return (int(m.group(1)), int(m.group(2))) if m else None
ios = sorted((r for r in devices if version(r)), key=version)
for runtime in reversed(ios):
    phones = [d for d in devices[runtime] if d["name"].startswith("iPhone")]
    if phones:
        print(phones[0]["udid"])
        break
else:
    sys.exit("no iPhone simulator")
'
