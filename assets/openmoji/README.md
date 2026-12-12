<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# OpenMoji graphics

hol offers these graphics as item images when searching for images
(ADR 0011). They are embedded into the server binary.

- `svg/`: graphics from [OpenMoji](https://openmoji.org) 17.0.0, unchanged.
  All emojis designed by OpenMoji – the open-source emoji and icon project.
  License: [CC BY-SA 4.0](../../LICENSES/CC-BY-SA-4.0.txt). Each graphic's
  author is named in `index.json` and credited in the app.
- `index.json`: names, authors and keywords, from OpenMoji's
  `openmoji.json` (CC BY-SA 4.0) and German keywords from the Unicode CLDR
  annotations 49 ([Unicode-3.0](../../LICENSES/Unicode-3.0.txt)).

To update, unpack the npm packages and run the script:

```sh
npm pack openmoji cldr-annotations-full
mkdir openmoji cldr
tar xzf openmoji-*.tgz -C openmoji && tar xzf cldr-annotations-full-*.tgz -C cldr
python3 assets/openmoji/update.py openmoji/package cldr/package
```

Add emojis to the lists in `update.py`. The emoji used as the source icon
(`OPENMOJI_ICON` in `src/image_search.rs`) must stay in the selection.
