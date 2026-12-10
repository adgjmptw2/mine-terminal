// Split layout of one tab, as a plain tree (no DOM here, so `node --test` can check it).
//
//   leaf:  { type: "pane", id }
//   split: { type: "split", dir: "row" | "col", ratio, a, b }
//          row = side by side (a left, b right); col = stacked (a top, b bottom). ratio = a's share, 0..1.
//
// Every function returns a new tree; inputs are never changed.

export const MIN_RATIO = 0.08;

export function leaf(id) {
  return { type: "pane", id };
}

export function paneIds(node) {
  if (!node) return [];
  return node.type === "pane" ? [node.id] : [...paneIds(node.a), ...paneIds(node.b)];
}

/** Replace pane `id` with a split holding it and a new pane `newId` (after it: right for "row", below for "col"). */
export function split(node, id, dir, newId) {
  if (node.type === "pane") {
    return node.id === id ? { type: "split", dir, ratio: 0.5, a: node, b: leaf(newId) } : node;
  }
  return { ...node, a: split(node.a, id, dir, newId), b: split(node.b, id, dir, newId) };
}

/** Remove pane `id`; its sibling takes the parent's place. Returns null when the last pane goes. */
export function remove(node, id) {
  if (!node) return null;
  if (node.type === "pane") return node.id === id ? null : node;
  const a = remove(node.a, id);
  const b = remove(node.b, id);
  if (!a) return b;
  if (!b) return a;
  return { ...node, a, b };
}

/** Rectangles for every pane inside `box` ({x, y, w, h}, any unit), keyed by pane id. */
export function rects(node, box = { x: 0, y: 0, w: 1, h: 1 }, out = new Map()) {
  if (!node) return out;
  if (node.type === "pane") {
    out.set(node.id, box);
    return out;
  }
  if (node.dir === "row") {
    const wa = box.w * node.ratio;
    rects(node.a, { x: box.x, y: box.y, w: wa, h: box.h }, out);
    rects(node.b, { x: box.x + wa, y: box.y, w: box.w - wa, h: box.h }, out);
  } else {
    const ha = box.h * node.ratio;
    rects(node.a, { x: box.x, y: box.y, w: box.w, h: ha }, out);
    rects(node.b, { x: box.x, y: box.y + ha, w: box.w, h: box.h - ha }, out);
  }
  return out;
}

/** Divider lines between split halves: [{ path, dir, x, y, w, h }] in the same units as `rects`. */
export function dividers(node, box = { x: 0, y: 0, w: 1, h: 1 }, path = [], out = []) {
  if (!node || node.type === "pane") return out;
  if (node.dir === "row") {
    const wa = box.w * node.ratio;
    out.push({ path, dir: "row", x: box.x + wa, y: box.y, w: 0, h: box.h, box });
    dividers(node.a, { x: box.x, y: box.y, w: wa, h: box.h }, [...path, "a"], out);
    dividers(node.b, { x: box.x + wa, y: box.y, w: box.w - wa, h: box.h }, [...path, "b"], out);
  } else {
    const ha = box.h * node.ratio;
    out.push({ path, dir: "col", x: box.x, y: box.y + ha, w: box.w, h: 0, box });
    dividers(node.a, { x: box.x, y: box.y, w: box.w, h: ha }, [...path, "a"], out);
    dividers(node.b, { x: box.x, y: box.y + ha, w: box.w, h: box.h - ha }, [...path, "b"], out);
  }
  return out;
}

const clampRatio = (r) => Math.min(1 - MIN_RATIO, Math.max(MIN_RATIO, r));

/** Set the ratio of the split at `path` (a list of "a"/"b" steps from the root). */
export function setRatio(node, path, ratio) {
  if (!node || node.type === "pane") return node;
  if (path.length === 0) return { ...node, ratio: clampRatio(ratio) };
  const [step, ...rest] = path;
  return { ...node, [step]: setRatio(node[step], rest, ratio) };
}

/**
 * Grow pane `id` toward `direction` ("left" | "right" | "up" | "down") by `delta` (a share of the split it
 * belongs to): moves the nearest enclosing divider on that side.
 */
export function resize(node, id, direction, delta) {
  const dir = direction === "left" || direction === "right" ? "row" : "col";
  // The pane must be in `a` to move the divider right/down, in `b` to move it left/up.
  const wantSide = direction === "right" || direction === "down" ? "a" : "b";
  const path = pathTo(node, id);
  if (!path) return node;
  for (let i = path.length - 1; i >= 0; i--) {
    const parentPath = path.slice(0, i);
    const parent = at(node, parentPath);
    if (parent.dir === dir && path[i] === wantSide) {
      const sign = wantSide === "a" ? 1 : -1;
      return setRatio(node, parentPath, parent.ratio + sign * delta);
    }
  }
  return node;
}

function at(node, path) {
  return path.reduce((n, step) => n[step], node);
}

export function pathTo(node, id, path = []) {
  if (!node) return null;
  if (node.type === "pane") return node.id === id ? path : null;
  return pathTo(node.a, id, [...path, "a"]) || pathTo(node.b, id, [...path, "b"]);
}

/** The pane next to `id` in `direction`, picked by overlap on the other axis, then by distance. */
export function neighbor(node, id, direction) {
  const all = rects(node);
  const r = all.get(id);
  if (!r) return null;
  const eps = 1e-9;
  let best = null;
  let bestScore = -Infinity;
  for (const [other, o] of all) {
    if (other === id) continue;
    let gap;
    let overlap;
    if (direction === "left" || direction === "right") {
      gap = direction === "left" ? r.x - (o.x + o.w) : o.x - (r.x + r.w);
      overlap = Math.min(r.y + r.h, o.y + o.h) - Math.max(r.y, o.y);
    } else {
      gap = direction === "up" ? r.y - (o.y + o.h) : o.y - (r.y + r.h);
      overlap = Math.min(r.x + r.w, o.x + o.w) - Math.max(r.x, o.x);
    }
    if (gap < -eps || overlap <= eps) continue;
    const score = overlap - gap * 10;
    if (score > bestScore) {
      bestScore = score;
      best = other;
    }
  }
  return best;
}
