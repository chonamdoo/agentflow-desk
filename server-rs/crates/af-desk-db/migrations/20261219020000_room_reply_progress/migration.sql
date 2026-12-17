CREATE TABLE p4_room_reply_chains (
    room_id TEXT NOT NULL,
    chain_id TEXT PRIMARY KEY NOT NULL,
    completed INTEGER NOT NULL DEFAULT 0,
    invalidated INTEGER NOT NULL DEFAULT 0,
    request_count INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE p4_room_reply_origins (
    room_id TEXT NOT NULL,
    chain_id TEXT NOT NULL,
    origin_message_id TEXT PRIMARY KEY NOT NULL,
    recipient_count INTEGER,
    recipients TEXT,
    CHECK ((recipient_count IS NULL AND recipients IS NULL)
        OR (recipient_count > 0 AND recipient_count = json_array_length(recipients)))
);
CREATE INDEX p4_room_reply_origin_chain ON p4_room_reply_origins(room_id,chain_id);
CREATE TABLE p4_room_reply_pairs (
    room_id TEXT NOT NULL,
    chain_id TEXT NOT NULL,
    origin_message_id TEXT NOT NULL,
    recipient_id TEXT NOT NULL,
    assigned_generation TEXT,
    execution_generation TEXT,
    handoff_hop INTEGER,
    reply_message_id TEXT,
    reply_digest TEXT,
    PRIMARY KEY(room_id,origin_message_id,recipient_id),
    UNIQUE(room_id,reply_message_id),
    CHECK ((reply_message_id IS NULL AND reply_digest IS NULL)
        OR (reply_message_id IS NOT NULL AND reply_digest IS NOT NULL AND execution_generation IS NOT NULL))
);
CREATE INDEX p4_room_reply_pair_chain ON p4_room_reply_pairs(room_id,chain_id);
CREATE TABLE p4_room_reply_requests (
    room_id TEXT NOT NULL,
    chain_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(room_id,chain_id,request_id)
);
CREATE TRIGGER p4_room_reply_chain_created AFTER INSERT ON p4_room_chains BEGIN
    INSERT INTO p4_room_reply_chains(room_id,chain_id) VALUES(NEW.room_id,NEW.chain_id);
END;
CREATE TRIGGER p4_room_reply_chain_state AFTER UPDATE OF state ON p4_rooms BEGIN
    UPDATE p4_room_reply_chains SET completed=1
    WHERE NEW.state='COMPLETED' AND room_id=NEW.room_id
      AND chain_id=COALESCE(NEW.active_chain_id,OLD.active_chain_id);
END;
CREATE TRIGGER p4_room_reply_message_deleted AFTER DELETE ON p4_room_messages BEGIN
    UPDATE p4_room_reply_chains SET invalidated=1
    WHERE room_id=OLD.room_id AND chain_id=OLD.chain_id AND
        (EXISTS(SELECT 1 FROM p4_room_reply_origins WHERE origin_message_id=OLD.msg_id)
        OR EXISTS(SELECT 1 FROM p4_room_reply_pairs WHERE room_id=OLD.room_id AND reply_message_id=OLD.msg_id));
    DELETE FROM p4_room_reply_pairs WHERE room_id=OLD.room_id AND
        (origin_message_id=OLD.msg_id OR reply_message_id=OLD.msg_id);
    DELETE FROM p4_room_reply_origins WHERE origin_message_id=OLD.msg_id;
END;
CREATE TRIGGER p4_room_reply_room_deleted AFTER DELETE ON p4_rooms BEGIN
    DELETE FROM p4_room_reply_pairs WHERE room_id=OLD.room_id;
    DELETE FROM p4_room_reply_origins WHERE room_id=OLD.room_id;
    DELETE FROM p4_room_reply_requests WHERE room_id=OLD.room_id;
    DELETE FROM p4_room_reply_chains WHERE room_id=OLD.room_id;
END;
CREATE TRIGGER p4_room_reply_room_purged AFTER INSERT ON history_purge WHEN NEW.kind='room' BEGIN
    DELETE FROM p4_room_reply_pairs WHERE room_id=NEW.owner_id;
    DELETE FROM p4_room_reply_origins WHERE room_id=NEW.owner_id;
    DELETE FROM p4_room_reply_requests WHERE room_id=NEW.owner_id;
    DELETE FROM p4_room_reply_chains WHERE room_id=NEW.owner_id;
END;
