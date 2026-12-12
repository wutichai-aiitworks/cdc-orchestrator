// Pure parts of the v-modal directive (cdc-native-ui/utils/modal.ts): focus trap and dialog stack.
import test from "node:test"
import assert from "node:assert/strict"

import { ModalStack, initialFocusIndex, trapTarget } from "../../cdc-native-ui/utils/modal.ts"

test("Tab wraps from the last element to the first, Shift+Tab the other way", () => {
  assert.equal(trapTarget(3, 2, false), 0)
  assert.equal(trapTarget(3, 0, true), 2)
})

test("Tab inside the dialog is left to the browser", () => {
  assert.equal(trapTarget(3, 0, false), null)
  assert.equal(trapTarget(3, 1, true), null)
})

test("focus outside the focusable elements is pulled back in", () => {
  assert.equal(trapTarget(3, -1, false), 0)
  assert.equal(trapTarget(3, -1, true), 2)
})

test("a dialog with nothing focusable traps nothing", () => {
  assert.equal(trapTarget(0, -1, false), null)
})

test("only the innermost dialog is on top", () => {
  const s = new ModalStack<string>()
  s.push("form")
  s.push("confirm")
  assert.ok(s.isTop("confirm"))
  assert.ok(!s.isTop("form"))
  s.remove("confirm")
  assert.ok(s.isTop("form"))
  s.remove("form")
  assert.equal(s.size, 0)
  assert.ok(!s.isTop("form"))
})

test("pushing an open dialog again moves it to the top without duplicating it", () => {
  const s = new ModalStack<string>()
  s.push("a")
  s.push("b")
  s.push("a")
  assert.equal(s.size, 2)
  assert.ok(s.isTop("a"))
})

test("first focus prefers autofocus, then a field, then a button", () => {
  assert.equal(initialFocusIndex(["button", "field", "autofocus"]), 2)
  assert.equal(initialFocusIndex(["button", "field", "button"]), 1)
  // A confirm dialog: Cancel (first button) gets focus, not the destructive action.
  assert.equal(initialFocusIndex(["button", "button"]), 0)
  assert.equal(initialFocusIndex(["other"]), 0)
  assert.equal(initialFocusIndex([]), -1)
})
