/*
    Free icon placement for the Normandy Desktop fork: pure functions, no QML types, so they can be unit
    tested with qmltestrunner (scratch/desktop-fork-tests/tst_freeplacement.qml).

    SPDX-License-Identifier: GPL-2.0-or-later
*/
.pragma library

// Stored positions: { "<WxH>": { "<item name>": [x, y], ... }, ... }  (x, y = top-left of the icon cell, in px)

// Placement options "o" used below:
//   cellW, cellH   size of one icon cell (what Plasma's grid used as cell size)
//   viewW, viewH   size of the visible desktop area
//   rows           true = fill row by row (Plasma "arrangement" 0), false = column by column
//   rtl            true = start at the right edge (Plasma "alignment" 1)

// Reads the JSON string kept in the "freePositions" config entry. Anything that is not an object of
// objects of [x, y] pairs is dropped; junk, empty text or null give {} (never throws).
function parsePositions(text) {
    let data;
    try {
        data = JSON.parse(text);
    } catch (e) {
        return {};
    }
    const out = {};
    if (!data || typeof data !== "object" || Array.isArray(data)) {
        return out;
    }
    for (const res in data) {
        const items = data[res];
        if (!items || typeof items !== "object" || Array.isArray(items)) {
            continue;
        }
        out[res] = {};
        for (const key in items) {
            const p = items[key];
            if (Array.isArray(p) && p.length === 2 && isFinite(p[0]) && isFinite(p[1])) {
                out[res][key] = [Number(p[0]), Number(p[1])];
            }
        }
    }
    return out;
}

function resolutionKey(w, h) {
    return Math.round(w) + "x" + Math.round(h);
}

// Keeps a w x h rectangle at (x, y) inside the view. A rectangle bigger than the view is put at 0.
function clampToView(x, y, w, h, viewW, viewH) {
    return [Math.round(Math.max(0, Math.min(x, viewW - w))),
            Math.round(Math.max(0, Math.min(y, viewH - h)))];
}

// Top-left corner of the n-th slot (0 based) in Plasma's flow order.
// Past the visible area the slots keep going down (rows) or to the right (columns), so the desktop scrolls.
function slotAt(n, o) {
    const perLine = Math.max(1, Math.floor((o.rows ? o.viewW / o.cellW : o.viewH / o.cellH)));
    const line = Math.floor(n / perLine);
    const pos = n % perLine;
    const col = o.rows ? pos : line;
    const row = o.rows ? line : pos;
    const nCols = Math.max(1, Math.floor(o.viewW / o.cellW));
    let x;
    if (o.rtl && col < nCols) {
        x = o.viewW - (col + 1) * o.cellW;
    } else if (o.rtl) {
        // shortcut: columns that do not fit RTL continue to the right of the screen,
        // upgrade if a leftward-scrolling desktop is ever wanted
        x = o.viewW + (col - nCols) * o.cellW;
    } else {
        x = col * o.cellW;
    }
    return [Math.round(x), Math.round(row * o.cellH)];
}

function overlaps(x, y, w, h, r) {
    return x < r[0] + w && x + w > r[0] && y < r[1] + h && y + h > r[1];
}

// items: [{key}] in model order. stored: { key: [x, y] } for the current resolution.
// Returns { pos: { key: [x, y] }, fresh: [keys that had no stored position] }.
// Stored positions are kept (clamped to the view); every other item takes the first slot that does not
// overlap an icon already placed.
function place(items, stored, o) {
    const res = { pos: {}, fresh: [] };
    if (!(o.cellW > 0) || !(o.cellH > 0) || !(o.viewW > 0) || !(o.viewH > 0)) {
        return res;
    }
    const taken = [];
    const pending = [];
    for (const it of items) {
        if (res.pos[it.key]) {
            continue;
        }
        const s = stored ? stored[it.key] : undefined;
        if (s) {
            const p = clampToView(s[0], s[1], o.cellW, o.cellH, o.viewW, o.viewH);
            res.pos[it.key] = p;
            taken.push(p);
        } else {
            res.pos[it.key] = null;
            pending.push(it.key);
        }
    }
    // every placed cell blocks at most 4 slots, so this bound always finds a free one
    const limit = 5 * items.length + 10;
    let n = 0;
    for (const key of pending) {
        let p;
        for (; n <= limit; n++) {
            p = slotAt(n, o);
            if (!taken.some(r => overlaps(p[0], p[1], o.cellW, o.cellH, r))) {
                break;
            }
        }
        res.pos[key] = p;
        res.fresh.push(key);
        taken.push(p);
        n++;
    }
    return res;
}

// Drop of a (multi) selection. entries: [{key, offX, offY}] where off = item top-left minus grab point
// (what FolderModel.dragCursorOffset returns). drop = {x, y} cursor position in desktop coordinates.
// Keeps each icon at the same place relative to the grab point, so the group keeps its shape; the whole
// group is shifted as one if it would leave the view.
function placeMoved(entries, drop, o) {
    const out = {};
    if (entries.length === 0) {
        return out;
    }
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const e of entries) {
        minX = Math.min(minX, drop.x + e.offX);
        minY = Math.min(minY, drop.y + e.offY);
        maxX = Math.max(maxX, drop.x + e.offX + o.cellW);
        maxY = Math.max(maxY, drop.y + e.offY + o.cellH);
    }
    let dx = 0, dy = 0;
    if (o.viewW > 0 && o.viewH > 0) {
        if (maxX > o.viewW) dx = o.viewW - maxX;
        if (maxY > o.viewH) dy = o.viewH - maxY;
        if (minX + dx < 0) dx = -minX;
        if (minY + dy < 0) dy = -minY;
    }
    for (const e of entries) {
        out[e.key] = [Math.round(drop.x + e.offX + dx), Math.round(drop.y + e.offY + dy)];
    }
    return out;
}

// Renames an item in every stored resolution (after a file rename), so it keeps its place.
function renameKey(all, oldKey, newKey) {
    for (const res in all) {
        if (all[res][oldKey]) {
            all[res][newKey] = all[res][oldKey];
            delete all[res][oldKey];
        }
    }
    return all;
}

// Rubber band: indices (ascending) of the rects {x, y, w, h} that intersect the band rect.
function itemsInRect(rects, band) {
    const out = [];
    for (let i = 0; i < rects.length; i++) {
        const r = rects[i];
        if (r && band.x + band.w >= r.x && band.y + band.h >= r.y && r.x + r.w >= band.x && r.y + r.h >= band.y) {
            out.push(i);
        }
    }
    return out;
}

// Arrow keys: index of the rect whose centre is nearest in direction dir ("left", "right", "up", "down")
// from rect cur, or -1. Items must lie in that half plane; sideways distance counts double.
// With no current item (cur < 0) the first item is returned.
function nearestInDirection(rects, cur, dir) {
    if (rects.length === 0) {
        return -1;
    }
    if (cur < 0 || cur >= rects.length || !rects[cur]) {
        return 0;
    }
    const c = rects[cur];
    const cx = c.x + c.w / 2, cy = c.y + c.h / 2;
    let best = -1, bestScore = Infinity;
    for (let i = 0; i < rects.length; i++) {
        const r = rects[i];
        if (i === cur || !r) {
            continue;
        }
        const dx = r.x + r.w / 2 - cx, dy = r.y + r.h / 2 - cy;
        let main, side;
        if (dir === "left") { main = -dx; side = dy; }
        else if (dir === "right") { main = dx; side = dy; }
        else if (dir === "up") { main = -dy; side = dx; }
        else { main = dy; side = dx; }
        if (main <= 0) {
            continue;
        }
        const score = main + 2 * Math.abs(side);
        if (score < bestScore) {
            bestScore = score;
            best = i;
        }
    }
    return best;
}
