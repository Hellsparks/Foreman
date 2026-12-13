-- Web Push: one row per browser or phone that asked to be notified.
-- endpoint/p256dh/auth come from the browser's PushSubscription; origin is the
-- address it subscribed from (notification links are built on it); events is a
-- JSON array of the kinds it wants.

CREATE TABLE IF NOT EXISTS push_subscription (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    endpoint    TEXT NOT NULL UNIQUE,
    p256dh      TEXT NOT NULL,
    auth        TEXT NOT NULL,
    origin      TEXT NOT NULL,
    label       TEXT NOT NULL,
    events      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    last_ok_at  TEXT,
    last_error  TEXT
);
