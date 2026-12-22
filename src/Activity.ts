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

export type ActiveSession = {
    session_id: string;
    activity: Activity;
    started_at: number;
    ends_at: number;
};
