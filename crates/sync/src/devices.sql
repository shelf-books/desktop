PRAGMA synchronous = FULL;

CREATE TABLE IF NOT EXISTS key (secret BLOB);
CREATE TABLE IF NOT EXISTS devices (id TEXT PRIMARY KEY, name TEXT, seen INTEGER);

-- received: the other device shared the library with this one, so the right is ours.
CREATE TABLE IF NOT EXISTS shared (
    device TEXT, library TEXT, access TEXT, received INTEGER,
    PRIMARY KEY (device, library)
);
CREATE TABLE IF NOT EXISTS files (sha256 TEXT PRIMARY KEY, path TEXT);
