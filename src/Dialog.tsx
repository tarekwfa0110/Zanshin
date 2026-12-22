import { useEffect, useRef } from "react";
import type { KeyboardEvent, ReactNode, RefObject } from "react";

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

type DialogProps = {
  ariaLabel: string;
  className?: string;
  onClose: () => void;
  canClose?: boolean;
  returnFocusRef?: RefObject<HTMLElement | null>;
  children: ReactNode;
};

export default function Dialog({
  ariaLabel,
  className,
  onClose,
  canClose = true,
  returnFocusRef,
  children,
}: DialogProps) {
  const dialogRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  const canCloseRef = useRef(canClose);
  const returnFocusRefLatest = useRef(returnFocusRef);
  onCloseRef.current = onClose;
  canCloseRef.current = canClose;
  returnFocusRefLatest.current = returnFocusRef;

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!dialog.contains(document.activeElement)) {
      const autofocus = dialog.querySelector<HTMLElement>("[data-autofocus]");
      (autofocus ?? dialog).focus();
    }
    return () => {
      const preferred = returnFocusRefLatest.current?.current ?? previouslyFocused;
      if (preferred?.isConnected) preferred.focus();
    };
  }, []);

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      if (canCloseRef.current) {
        event.stopPropagation();
        onCloseRef.current();
      }
      return;
    }
    if (event.key !== "Tab") return;
    const dialog = dialogRef.current;
    if (!dialog) return;
    const focusable = Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
    if (focusable.length === 0) {
      event.preventDefault();
      dialog.focus();
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    const active = document.activeElement;
    if (event.shiftKey) {
      if (active === first || active === dialog || !dialog.contains(active)) {
        event.preventDefault();
        last.focus();
      }
    } else if (active === dialog || active === last || !dialog.contains(active)) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <div
      className="veil"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && canCloseRef.current) {
          onCloseRef.current();
        }
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label={ariaLabel}
        tabIndex={-1}
        onKeyDown={handleKeyDown}
        className={className ? `panel ${className}` : "panel"}
      >
        {children}
      </div>
    </div>
  );
}
