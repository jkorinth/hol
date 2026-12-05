// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

// Loaded as a file, not inline, so the Content-Security-Policy needs no
// 'unsafe-inline'.
import init from "./hol_web.js";

init({ module_or_path: "/hol_web_bg.wasm" });
