import type { PendingClosure } from "./useActiveSession";

export default function PendingClosureWarnings({
  pendingClosures,
}: {
  pendingClosures: PendingClosure[];
}) {
  return (
    <>
      {pendingClosures
        .map((close) => ({
          ...close,
          secondsLeft: Math.max(
            0,
            Math.ceil(close.expires_at - Math.floor(Date.now() / 1000)),
          ),
        }))
        .filter((close) => close.secondsLeft <= 15)
        .map((close) => (
          <p
            key={`${close.name}:${close.expires_at}`}
            role="alert"
            className="callout warning pending-warning"
          >
            {close.name} will close in {close.secondsLeft}s - save your work now.
          </p>
        ))}
    </>
  );
}
