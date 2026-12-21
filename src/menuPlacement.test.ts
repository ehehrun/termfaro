import assert from "node:assert/strict";
import test from "node:test";
import { placeAnchoredMenu } from "./menuPlacement.ts";

test("anchored menu stays below when it fits and flips above a bottom-edge button", () => {
  const viewport = { width: 400, height: 400 };
  const size = { width: 180, height: 160 };
  const below = placeAnchoredMenu(
    { top: 100, bottom: 124, right: 390 },
    size,
    viewport,
  );
  assert.equal(below.top, 129);
  assert.equal(below.left + size.width, 390);
  const above = placeAnchoredMenu(
    { top: 350, bottom: 374, right: 390 },
    size,
    viewport,
  );
  assert.equal(above.top + size.height, 345);
  assert.ok(above.top >= 8);
});

test("horizontal window edges clamp the whole menu without moving its anchor", () => {
  const anchor = { top: 30, bottom: 54, right: 20 };
  const original = { ...anchor };
  const left = placeAnchoredMenu(
    anchor,
    { width: 220, height: 90 },
    { width: 320, height: 300 },
  );
  assert.equal(left.left, 8);
  const right = placeAnchoredMenu(
    { ...anchor, right: 500 },
    { width: 220, height: 90 },
    { width: 320, height: 300 },
  );
  assert.equal(right.left + 220, 312);
  assert.deepEqual(anchor, original);
});

test("a menu too tall for either side chooses the larger side and allows bounded scrolling", () => {
  const positioned = placeAnchoredMenu(
    { top: 140, bottom: 164, right: 260 },
    { width: 180, height: 500 },
    { width: 320, height: 300 },
  );
  assert.equal(positioned.top, 8);
  assert.equal(positioned.maxHeight, 127);
  assert.equal(positioned.top + positioned.maxHeight, 135);
  const lower = placeAnchoredMenu(
    { top: 30, bottom: 54, right: 260 },
    { width: 180, height: 500 },
    { width: 320, height: 300 },
  );
  assert.equal(lower.top, 59);
  assert.equal(lower.maxHeight, 233);
});

test("a menu wider than the window is constrained to the usable viewport", () => {
  const positioned = placeAnchoredMenu(
    { top: 60, bottom: 84, right: 210 },
    { width: 600, height: 120 },
    { width: 240, height: 300 },
  );
  assert.equal(positioned.maxWidth, 224);
  assert.equal(positioned.left, 8);
});
