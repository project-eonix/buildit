import { type RefObject, useEffect } from "react";

export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName.toLowerCase();
  return (
    tag === "input" ||
    tag === "textarea" ||
    tag === "select" ||
    target.isContentEditable
  );
}

/**
 * Focuses the given search input when pressing `/` outside a text field.
 */
export function useSlashFocus(ref: RefObject<HTMLInputElement | null>, enabled = true): void {
  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "/" || e.metaKey || e.ctrlKey || e.altKey) return;
      if (isTypingTarget(e.target)) return;
      // Do not steal focus when a dialog/drawer is open above this view.
      if (document.querySelector('[role="dialog"]')) return;
      if (!ref.current) return;
      e.preventDefault();
      ref.current.focus();
      ref.current.select();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [ref, enabled]);
}

/**
 * Calls `onEscape` when pressing Escape (respecting `e.defaultPrevented` so
 * topmost overlays consume the event first).
 */
export function useEscape(
  onEscape: () => void,
  enabled = true,
  options?: { ignoreWhenDialogOpen?: boolean }
): void {
  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (options?.ignoreWhenDialogOpen && document.querySelector('[role="dialog"]')) {
        return;
      }
      e.preventDefault();
      onEscape();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onEscape, enabled, options?.ignoreWhenDialogOpen]);
}
