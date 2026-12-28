import { useEffect, useRef } from "react";

type SessionControlsProps = {
  isConfirmingEnd: boolean;
  isPaused: boolean;
  isBusy: boolean;
  onRequestEnd: () => void;
  onCancelEnd: () => void;
  onConfirmEnd: () => void;
  onPause: () => void;
  onBreak: () => void;
  onResume: () => void;
  onExtend: (minutes: number) => void;
};

export default function SessionControls({
  isConfirmingEnd,
  isPaused,
  isBusy,
  onRequestEnd,
  onCancelEnd,
  onConfirmEnd,
  onPause,
  onBreak,
  onResume,
  onExtend,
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
          <>
            {isPaused ? (
              <button
                type="button"
                onClick={onResume}
                disabled={isBusy}
                className="btn"
                title="Alt+P"
              >
                Resume
              </button>
            ) : (
              <>
                <button
                  ref={endEarlyButtonRef}
                  type="button"
                  onClick={onRequestEnd}
                  className="btn"
                >
                  End early
                </button>
                <button
                  type="button"
                  onClick={onPause}
                  disabled={isBusy}
                  className="textlink"
                  title="Alt+P"
                >
                  Pause
                </button>
                <button
                  type="button"
                  onClick={onBreak}
                  disabled={isBusy}
                  className="textlink"
                >
                  5-min break
                </button>
                <button
                  type="button"
                  onClick={() => onExtend(10)}
                  disabled={isBusy}
                  className="textlink"
                >
                  +10 min
                </button>
                <button
                  type="button"
                  onClick={() => onExtend(25)}
                  disabled={isBusy}
                  className="textlink"
                >
                  +25 min
                </button>
              </>
            )}
          </>
        )}
        <button
          type="button"
          onClick={onConfirmEnd}
          disabled={isBusy}
          className="textlink danger"
        >
          Emergency exit
        </button>
      </div>
    </div>
  );
}
