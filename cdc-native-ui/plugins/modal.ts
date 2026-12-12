// `v-modal="close"` on a dialog's overlay (`.modal-overlay`) makes it behave as a modal dialog:
// - the panel (first child) gets role="dialog" + aria-modal, labelled by its first heading,
//   unless the overlay or panel already declares a role (alertdialog stays alertdialog);
// - focus moves into the dialog, Tab / Shift+Tab stay inside it, and focus returns to the
//   element that opened it when the dialog closes;
// - Escape calls `close` (only the top dialog, so a confirm over a form closes alone);
// - the page behind does not scroll while a dialog is open.
// Put it on the element that is created and removed with the dialog (the `v-if` one).
import type { Directive } from "vue"
import { FOCUSABLE, ModalStack, initialFocusIndex, trapTarget } from "~/utils/modal"

type Close = (() => void) | undefined

interface ModalState {
  close: Close
  opener: HTMLElement | null
  onKey: (e: KeyboardEvent) => void
}

const stack = new ModalStack<HTMLElement>()
const states = new WeakMap<HTMLElement, ModalState>()
let idSeq = 0

const visible = (el: HTMLElement) => el.offsetParent !== null || el.getClientRects().length > 0

function focusables(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(visible)
}

function kindOf(el: HTMLElement): "autofocus" | "field" | "button" | "other" {
  if (el.hasAttribute("autofocus")) return "autofocus"
  if (/^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) return "field"
  if (el.tagName === "BUTTON") return "button"
  return "other"
}

function labelDialog(overlay: HTMLElement) {
  // Some dialogs declare the role on the overlay, most on the panel (its first child).
  const panel = (overlay.firstElementChild as HTMLElement | null) ?? overlay
  const dialog = overlay.getAttribute("role") ? overlay : panel
  if (!dialog.getAttribute("role")) dialog.setAttribute("role", "dialog")
  dialog.setAttribute("aria-modal", "true")
  if (!dialog.hasAttribute("aria-labelledby") && !dialog.hasAttribute("aria-label")) {
    const heading = dialog.querySelector<HTMLElement>("h1, h2, h3, h4")
    if (heading) {
      heading.id ||= `modal-title-${++idSeq}`
      dialog.setAttribute("aria-labelledby", heading.id)
    }
  }
  return dialog
}

function focusFirst(dialog: HTMLElement) {
  if (dialog.contains(document.activeElement)) return
  const els = focusables(dialog)
  const i = initialFocusIndex(els.map(kindOf))
  if (i >= 0) {
    els[i].focus()
    return
  }
  dialog.tabIndex = -1
  dialog.focus()
}

function syncScrollLock() {
  document.body.style.overflow = stack.size > 0 ? "hidden" : ""
}

export const modal: Directive<HTMLElement, Close> = {
  mounted(el, binding) {
    const dialog = labelDialog(el)
    const state: ModalState = {
      close: binding.value,
      opener: document.activeElement instanceof HTMLElement ? document.activeElement : null,
      onKey: (e) => {
        if (!stack.isTop(el)) return
        if (e.key === "Escape") {
          if (!state.close) return
          e.stopPropagation()
          state.close()
          return
        }
        if (e.key !== "Tab") return
        const els = focusables(dialog)
        const target = trapTarget(els.length, els.indexOf(document.activeElement as HTMLElement), e.shiftKey)
        if (target === null) return
        e.preventDefault()
        els[target]?.focus()
      },
    }
    states.set(el, state)
    stack.push(el)
    syncScrollLock()
    // Listen on document so Escape works even when focus sits on <body> (after a click outside a field).
    document.addEventListener("keydown", state.onKey)
    requestAnimationFrame(() => focusFirst(dialog))
  },
  updated(el, binding) {
    const state = states.get(el)
    if (state) state.close = binding.value
  },
  beforeUnmount(el) {
    const state = states.get(el)
    stack.remove(el)
    syncScrollLock()
    if (!state) return
    document.removeEventListener("keydown", state.onKey)
    const opener = state.opener
    if (opener?.isConnected) requestAnimationFrame(() => opener.focus())
    states.delete(el)
  },
}

export default defineNuxtPlugin((nuxtApp) => {
  nuxtApp.vueApp.directive("modal", modal)
})
