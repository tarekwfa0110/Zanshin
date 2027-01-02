import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AppCandidate, WebsiteCandidate } from "./Activity";

export type CandidateIconMaps = {
  apps: Map<string, string | undefined>;
  websites: Map<string, string | undefined>;
};

const EMPTY: CandidateIconMaps = { apps: new Map(), websites: new Map() };

/** Icon lookups (by lowercase exe / domain) for activity cards and details. */
export function useCandidateIcons(): CandidateIconMaps {
  const [maps, setMaps] = useState<CandidateIconMaps>(EMPTY);

  useEffect(() => {
    let cancelled = false;
    const appsPromise = invoke<AppCandidate[]>("get_app_candidates").catch(() => []);
    const websitesPromise = invoke<WebsiteCandidate[]>("get_website_candidates", {
      includeBookmarks: false,
    }).catch(() => []);
    void Promise.all([appsPromise, websitesPromise]).then(([apps, websites]) => {
      if (cancelled) return;
      setMaps({
        apps: new Map(apps.map((candidate) => [candidate.exe.toLowerCase(), candidate.icon ?? undefined])),
        websites: new Map(
          websites.map((candidate) => [candidate.domain.toLowerCase(), candidate.icon ?? undefined]),
        ),
      });
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return maps;
}
