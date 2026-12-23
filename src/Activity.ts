export type Activity = {
    id: number;
    name: string;
    typical_time: string;
    duration_minutes: number;
    allowed_apps: string[];
    allowed_websites: string[];
};

export type ClosedApp = {
    name: string;
    path: string | null;
    title: string | null;
};

export type ClosedAppsBatch = {
    batch_id: number;
    apps: ClosedApp[];
};

export type ReopenOutcome = {
    batch_id: number;
    apps: ClosedApp[];
    launched: number;
    failed: ClosedApp[];
};

export type ActiveSession = {
    session_id: string;
    activity: Activity;
    started_at: number;
    ends_at: number;
};
