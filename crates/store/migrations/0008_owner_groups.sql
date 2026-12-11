-- Groups of owners ("Couple", "Parents"…): choices of the owner filter that show the members'
-- parts added up. A group holds nothing itself. Deleting an owner takes them out of the groups.
CREATE TABLE owner_group (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at  TEXT NOT NULL
);
CREATE TABLE owner_group_member (
    group_id  INTEGER NOT NULL REFERENCES owner_group(id) ON DELETE CASCADE,
    owner_id  INTEGER NOT NULL REFERENCES owner(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, owner_id)
);
CREATE INDEX idx_owner_group_member_owner ON owner_group_member(owner_id);
