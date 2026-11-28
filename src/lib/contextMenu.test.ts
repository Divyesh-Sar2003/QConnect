import { test } from "node:test";
import assert from "node:assert/strict";
import { MENU_ITEMS, MENU_LABELS, canGoBack, menuPosition, nextEnabled } from "./contextMenu.ts";

test("the menu has exactly Back and Refresh", () => {
  assert.deepEqual([...MENU_ITEMS], ["back", "refresh"]);
  assert.deepEqual(
    MENU_ITEMS.map((i) => MENU_LABELS[i]),
    ["Back", "Refresh"],
  );
});

test("Back is offered only when the router has an earlier entry", () => {
  assert.equal(canGoBack({ idx: 0 }), false, "first screen");
  assert.equal(canGoBack({ idx: 1 }), true);
  assert.equal(canGoBack({ idx: 7, usr: null, key: "abc" }), true);
  assert.equal(canGoBack(null), false);
  assert.equal(canGoBack(undefined), false);
  assert.equal(canGoBack("1"), false);
  assert.equal(canGoBack({}), false);
  assert.equal(canGoBack({ idx: "3" }), false, "a foreign state is not ours");
  assert.equal(canGoBack({ idx: Number.NaN }), false);
});

test("the menu stays inside the window", () => {
  const menu = { width: 160, height: 80 };
  const view = { width: 800, height: 600 };
  assert.deepEqual(menuPosition(100, 100, menu, view), { left: 100, top: 100 });
  assert.deepEqual(menuPosition(790, 590, menu, view), { left: 634, top: 514 });
  assert.deepEqual(menuPosition(0, 0, menu, view), { left: 6, top: 6 });
  // A window smaller than the menu: pinned to the margin, never negative.
  assert.deepEqual(menuPosition(50, 50, menu, { width: 100, height: 60 }), { left: 6, top: 6 });
});

test("arrow keys skip a disabled entry", () => {
  assert.equal(nextEnabled(0, 1, [true, true]), 1);
  assert.equal(nextEnabled(1, 1, [true, true]), 0);
  assert.equal(nextEnabled(1, 1, [false, true]), 1, "only Refresh is enabled");
  assert.equal(nextEnabled(1, -1, [false, true]), 1);
  assert.equal(nextEnabled(-1, 1, [false, true]), 1, "nothing focused yet");
  assert.equal(nextEnabled(0, 1, [false, false]), null);
});
