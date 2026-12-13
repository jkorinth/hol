#!/usr/bin/env python3
# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Copies the OpenMoji graphics hol offers as item images, with search keywords.

Usage: update.py OPENMOJI_PACKAGE CLDR_ANNOTATIONS_PACKAGE

Both arguments are unpacked npm packages (`npm pack openmoji
cldr-annotations-full`). Writes `svg/` and `index.json` next to this script.
"""

import json
import os
import shutil
import sys

# Whole groups, or (group, subgroup).
GROUPS = {"food-drink"}
SUBGROUPS = {("extras-openmoji", "food-drink")}
# Single emojis from other groups: things bought with groceries.
EXTRA = {
    # Seafood
    "1F41F", "1F980", "1F99E", "1F990", "1F991", "1F9AA", "1F419",
    # Plants and flowers
    "1F490", "1F337", "1F339", "1F33B", "1FAB4", "1F33F", "1F331", "1F344", "1F33E",
    # Household and drugstore
    "1F9F4", "1FA92", "1F9F9", "1F9FA", "1F9FB", "1FAA3", "1F9FC", "1FAA5", "1F9FD",
    "1F9F7", "1F56F", "1F50B", "1F4A1", "1F48A", "1FA79",
    # Shopping cart, the icon of this source in hol
    "1F6D2",
}
# German keywords for OpenMoji's own emojis, which CLDR does not know.
GERMAN = {
    "E0C0": ["Orange", "halbe Orange", "Obst"],
    "E0C1": ["Maultasche", "Maultaschen"],
    "E0C2": ["Linsen mit Spätzle", "Linsen", "Spätzle"],
    "E0C3": ["Brezel", "Breze", "Laugenbrezel"],
    "E0C4": ["Granatapfel", "Obst"],
    "E0C5": ["Latte Macchiato", "Kaffee", "Milchkaffee"],
    "E0C6": ["Kaffeebohne", "Kaffeebohnen", "Kaffee"],
    "E0C7": ["Kuchen", "Torte"],
    "E0C8": ["Champignon", "brauner Champignon", "Pilz", "Pilze"],
    "E0C9": ["Champignon", "weißer Champignon", "Pilz", "Pilze"],
    "E0CA": ["Brot", "Laib", "Mischbrot"],
    "E0CB": ["Glasflasche", "Flasche"],
    "E0CC": ["Plastikflasche", "Flasche", "Wasser"],
}


def words(text):
    return [w.strip() for w in text.split(",") if w.strip()]


def main(openmoji, cldr):
    here = os.path.dirname(os.path.abspath(__file__))
    with open(os.path.join(openmoji, "data", "openmoji.json"), encoding="utf-8") as f:
        emojis = json.load(f)
    with open(os.path.join(cldr, "annotations", "de", "annotations.json"), encoding="utf-8") as f:
        german = json.load(f)["annotations"]["annotations"]

    out = os.path.join(here, "svg")
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    index = []
    for e in emojis:
        wanted = (
            e["group"] in GROUPS
            or (e["group"], e["subgroups"]) in SUBGROUPS
            or e["hexcode"] in EXTRA
        )
        if not wanted or e["skintone"]:
            continue
        de = german.get(e["emoji"].replace("️", ""), {})
        de_name = (de.get("tts") or [None])[0]
        de_words = list(dict.fromkeys(de.get("tts", []) + de.get("default", [])))
        de_words += GERMAN.get(e["hexcode"], [])
        en_words = [e["annotation"]] + words(e["tags"]) + words(e["openmoji_tags"])
        index.append({
            "hexcode": e["hexcode"],
            "name": {"en": e["annotation"], "de": de_name or (de_words or [e["annotation"]])[0]},
            "author": e["openmoji_author"],
            "keywords": {
                "en": list(dict.fromkeys(en_words)),
                "de": list(dict.fromkeys(de_words)),
            },
        })
        shutil.copy(
            os.path.join(openmoji, "color", "svg", e["hexcode"] + ".svg"),
            os.path.join(out, e["hexcode"] + ".svg"),
        )
    with open(os.path.join(here, "index.json"), "w", encoding="utf-8") as f:
        json.dump(index, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(f"{len(index)} emojis")


if __name__ == "__main__":
    main(*sys.argv[1:3])
