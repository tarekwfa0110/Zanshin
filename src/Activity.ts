export type Activity = {
    id: number;
    name: string;
    typical_time: string;
    duration_minutes: number;
    allowed_apps: string[];
    allowed_websites: string[];
};

export type WindowPlacement = {
    show_cmd: number;
    flags: number;
    min_x: number;
    min_y: number;
    max_x: number;
    max_y: number;
    normal_left: number;
    normal_top: number;
    normal_right: number;
    normal_bottom: number;
    work_left: number;
    work_top: number;
    work_right: number;
    work_bottom: number;
};

export type ClosedApp = {
    name: string;
    path: string | null;
    title: string | null;
    placement?: WindowPlacement | null;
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
