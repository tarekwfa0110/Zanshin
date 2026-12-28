import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";

const STORAGE_KEY = "zanshin-zoom";
export const ZOOM_MIN = 0.5;
export const ZOOM_MAX = 2.5;
export const ZOOM_STEP = 0.1;

export function clampZoom(value: number): number {
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(value * 100) / 100));
}

export function zoomFromStored(raw: string | null): number {
  if (!raw) return 1;
  const parsed = Number(raw);
  return Number.isFinite(parsed) ? clampZoom(parsed) : 1;
}

/**
 * App zoom (Ctrl+wheel, Ctrl +/-/0). Applies the persisted level on mount,
 * handles the shortcuts, and exposes a small reset for the settings page.
 * Ctrl+wheel is intercepted so it zooms the app instead of scrolling a
 * scrollable panel by a huge delta.
 */
export function useZoom() {
  const [zoomLevel, setZoomLevel] = useState(() =>
    zoomFromStored(localStorage.getItem(STORAGE_KEY)),
  );
  const zoomRef = useRef(zoomLevel);

  const applyZoom = useCallback((next: number) => {
    const clamped = clampZoom(next);
    zoomRef.current = clamped;
    setZoomLevel(clamped);
    localStorage.setItem(STORAGE_KEY, String(clamped));
    try {
      const webview = getCurrentWebview();
      void webview.setZoom(clamped).catch(() => {});
    } catch {
      // Running in a plain browser (vite preview): no webview to zoom.
    }
  }, []);

  useEffect(() => {
    zoomRef.current = zoomLevel;
    if (zoomLevel !== 1) {
      try {
        void getCurrentWebview()
          .setZoom(zoomLevel)
          .catch(() => {});
      } catch {
        // Plain browser preview: nothing to zoom.
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      applyZoom(zoomRef.current + (event.deltaY < 0 ? ZOOM_STEP : -ZOOM_STEP));
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.ctrlKey || event.altKey || event.metaKey) return;
      if (event.key === "+" || event.key === "=") {
        event.preventDefault();
        applyZoom(zoomRef.current + ZOOM_STEP);
      } else if (event.key === "-") {
        event.preventDefault();
        applyZoom(zoomRef.current - ZOOM_STEP);
      } else if (event.key === "0") {
        event.preventDefault();
        applyZoom(1);
      }
    };
    window.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("wheel", onWheel);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [applyZoom]);

  return { zoomLevel, applyZoom, resetZoom: () => applyZoom(1) };
}
