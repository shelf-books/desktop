PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;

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
