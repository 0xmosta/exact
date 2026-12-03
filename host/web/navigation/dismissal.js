import { syncDocumentScrollLock } from "./scroll.js";

export const closingDialogs = new WeakMap();
const closingMark = "data-exact-dismissing";

export function clearDialogExit(dialog) {
  closingDialogs.delete(dialog);
  dialog.removeAttribute(closingMark);
}

export function leaveDialog(dialog, returnValue) {
  if (closingDialogs.has(dialog)) return true;
  const exit = dialog.style.getPropertyValue("--exact-exit-animation").trim();
  if (!dialog.open || !exit || exit === "none" || matchMedia("(prefers-reduced-motion: reduce)").matches) return false;
  for (const fn of globalThis.exact?.timelineReleasers ?? []) fn(dialog);
  // Stop the entrance before starting the exit, even when both use the same named keyframes.
  dialog.setAttribute(closingMark, "start");
  dialog.getAnimations();
  dialog.setAttribute(closingMark, "play");
  const animations = dialog.getAnimations().filter(a => a.animationName !== undefined && a.effect?.target === dialog);
  if (!animations.length) { clearDialogExit(dialog); return false; }
  closingDialogs.set(dialog, animations);
  Promise.allSettled(animations.map(a => a.finished)).then(() => {
    if (closingDialogs.get(dialog) !== animations) return;
    clearDialogExit(dialog);
    if (dialog.open && dialog.isConnected && !dialog.closest("[data-exiting]")) {
      dialog.close(returnValue);
      syncDocumentScrollLock();
    }
  });
  return true;
}
