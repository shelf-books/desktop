PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;

CREATE TABLE IF NOT EXISTS fields (
    item TEXT, field TEXT, value TEXT,
    time INTEGER, counter INTEGER,
    device TEXT, number INTEGER,
    PRIMARY KEY (item, field)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS by_number ON fields (device, number);
CREATE INDEX IF NOT EXISTS by_field ON fields (field, item, value);
CREATE INDEX IF NOT EXISTS by_time ON fields (time, counter);

-- Not the maximum of fields.number: the latest change of a device may be replaced.
CREATE TABLE IF NOT EXISTS have (device TEXT PRIMARY KEY, highest INTEGER) WITHOUT ROWID;

-- The names of a device since it restored backups. It makes changes under the last one.
CREATE TABLE IF NOT EXISTS renamed (number INTEGER PRIMARY KEY, device TEXT, name TEXT);
