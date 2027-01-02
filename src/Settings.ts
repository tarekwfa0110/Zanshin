import type { ThemeMode } from "./theme";

export type { ThemeMode };

export type Settings = {
  grace_period_secs: number;
  browser_exemption_enabled: boolean;
  auto_reopen_closed_apps: boolean;
  notify_session_start: boolean;
  notify_five_minute_warning: boolean;
  notify_expiry: boolean;
  notify_blocked_apps: boolean;
  notify_updates: boolean;
  extra_protected_apps: string[];
  onboarding_completed: boolean;
  theme: ThemeMode;
};

export const DEFAULT_SETTINGS: Settings = {
  grace_period_secs: 5,
  browser_exemption_enabled: true,
  auto_reopen_closed_apps: false,
  notify_session_start: true,
  notify_five_minute_warning: true,
  notify_expiry: true,
  notify_blocked_apps: true,
  notify_updates: true,
  extra_protected_apps: [],
  onboarding_completed: false,
  theme: "system",
};

export type BrowserRegistration = {
  browser: string;
  registered: boolean;
  manifest_path: string | null;
  manifest_valid: boolean;
  host_executable: string | null;
  allowed_ids: string[];
};

export type IntegrationStatus = {
  host_executable_present: boolean;
  host_executable_path: string | null;
  native_host_dir: string | null;
  extension_dir: string | null;
  firefox_extension_dir: string | null;
  install_script_path: string | null;
  registered_extension_ids: string[];
  last_connection_at: number | null;
  last_connection_extension_id: string | null;
  browsers: BrowserRegistration[];
};

export type EnforcementHealth = {
  session_id: string | null;
  healthy: boolean;
  error: string | null;
};

export type PendingClosure = {
  name: string;
  expires_at: number;
};
