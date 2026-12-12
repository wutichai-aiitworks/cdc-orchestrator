// Pure parts of the `v-modal` directive (plugins/modal.ts): which element gets focus next, and
// which open dialog answers Escape. Kept DOM-free so the unit tests run under plain Node.

/** Elements a keyboard user can Tab to inside a dialog. */
export const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "[tabindex]:not([tabindex='-1'])",
  "[contenteditable='true']",
].join(",")

/**
 * Index to focus after Tab (or Shift+Tab) inside a dialog with `count` focusable elements, when
 * `current` is focused (`-1` = focus is outside them, e.g. on the dialog itself).
 * Returns `null` when the browser's own move stays inside the dialog.
 */
export function trapTarget(count: number, current: number, shift: boolean): number | null {
  if (count <= 0) return null
  if (current < 0) return shift ? count - 1 : 0
  if (shift && current === 0) return count - 1
  if (!shift && current === count - 1) return 0
  return null
}

/** Open dialogs, innermost last: only the top one closes on Escape (a confirm over a form). */
export class ModalStack<T> {
  private items: T[] = []

  push(item: T) {
    this.remove(item)
    this.items.push(item)
  }

  remove(item: T) {
    this.items = this.items.filter((i) => i !== item)
  }

  isTop(item: T) {
    return this.items.length > 0 && this.items[this.items.length - 1] === item
  }

  get size() {
    return this.items.length
  }
}

/** First focus inside a newly opened dialog: an explicit [autofocus], then a form field, then a button. */
export function initialFocusIndex(kinds: Array<"autofocus" | "field" | "button" | "other">): number {
  for (const want of ["autofocus", "field", "button"] as const) {
    const i = kinds.indexOf(want)
    if (i >= 0) return i
  }
  return kinds.length ? 0 : -1
}
