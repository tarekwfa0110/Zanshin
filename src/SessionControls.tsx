import { useEffect, useRef } from "react";

type SessionControlsProps = {
  isConfirmingEnd: boolean;
  onRequestEnd: () => void;
  onCancelEnd: () => void;
  onConfirmEnd: () => void;
};

export default function SessionControls({
  isConfirmingEnd,
  onRequestEnd,
  onCancelEnd,
  onConfirmEnd,
}: SessionControlsProps) {
  const cancelButtonRef = useRef<HTMLButtonElement>(null);
  const endEarlyButtonRef = useRef<HTMLButtonElement>(null);
  const restoreEndEarlyFocusRef = useRef(false);

  useEffect(() => {
    if (isConfirmingEnd) {
      restoreEndEarlyFocusRef.current = false;
      cancelButtonRef.current?.focus();
    } else if (restoreEndEarlyFocusRef.current) {
      restoreEndEarlyFocusRef.current = false;
      endEarlyButtonRef.current?.focus();
    }
  }, [isConfirmingEnd]);

  return (
    <div className="session-controls">
      {isConfirmingEnd && (
        <div
          role="alertdialog"
          aria-label="Confirm ending focus session"
          className="confirm"
        >
          <span>End this focus session early?</span>
          <div className="confirm-actions">
            <button type="button" onClick={onConfirmEnd} className="btn">
              Confirm end
            </button>
            <button
              ref={cancelButtonRef}
              type="button"
              onClick={() => {
                restoreEndEarlyFocusRef.current = true;
                onCancelEnd();
              }}
              className="textlink"
            >
              Keep focusing
            </button>
          </div>
        </div>
      )}
      <div className="session-buttons">
        {!isConfirmingEnd && (
          <button
            ref={endEarlyButtonRef}
            type="button"
            onClick={onRequestEnd}
            className="btn"
          >
            End early
          </button>
        )}
        <button type="button" onClick={onConfirmEnd} className="textlink danger">
          Emergency exit
        </button>
      </div>
    </div>
  );
}
