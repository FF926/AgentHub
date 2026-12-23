"""Minimal current-profile stores for the Linux native reply integration test."""

import json
import sqlite3
import time


def seed_db(root, cli, sid):
    path = root / {"mimo": ".local/share/mimocode/mimocode.db",
                   "hermes": ".hermes/state.db",
                   "goose": ".local/share/goose/sessions/sessions.db"}[cli]
    path.parent.mkdir(parents=True)
    cwd = str(root / "work")
    now = int(time.time()) - 1
    db = sqlite3.connect(path)
    try:
        if cli == "mimo":
            db.execute("CREATE TABLE session(id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, "
                       "time_updated INT, time_archived INT, revert TEXT)")
            db.execute("CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, agent_id TEXT, "
                       "data TEXT, time_created INT)")
            db.execute("INSERT INTO session VALUES(?,?,NULL,?,NULL,NULL)", (sid, cwd, now*1000))
            msg = dict(role="assistant", finish="stop", time=dict(created=now*1000-1000, completed=now*1000))
            db.execute("INSERT INTO message VALUES('msg_final',?,'main',?,?)", (sid, json.dumps(msg), now*1000-1000))
        elif cli == "hermes":
            db.execute("CREATE TABLE sessions(id TEXT PRIMARY KEY,source TEXT,created_source TEXT,"
                       "cwd TEXT,archived INTEGER,end_reason TEXT)")
            db.execute("CREATE TABLE messages(session_id TEXT,role TEXT,timestamp REAL,content TEXT,"
                       "finish_reason TEXT,display_kind TEXT)")
            db.execute("INSERT INTO sessions VALUES (?,'local','acp',?,0,NULL)", (sid, cwd))
            db.executemany("INSERT INTO messages VALUES (?,?,?,?,?,'')",
                           [(sid, "user", now-1, "hello", None), (sid, "assistant", now, "world", "stop")])
        else:
            db.execute("CREATE TABLE sessions(id TEXT PRIMARY KEY, session_type TEXT, working_dir TEXT, name TEXT,"
                       "total_tokens INTEGER, updated_at TIMESTAMP, archived_at TIMESTAMP, parent_session_id TEXT)")
            db.execute("CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,"
                       "created_timestamp INTEGER,content_json TEXT,metadata_json TEXT)")
            db.execute("INSERT INTO sessions VALUES (?,'user',?,'Title',10,?,NULL,NULL)", (sid, cwd, now))
            for i, role in enumerate(("user", "assistant")):
                content = json.dumps([dict(type="text", text=["hello", "world"][i])])
                db.execute("INSERT INTO messages VALUES (?,?,?,?,?,NULL)", (i+1, sid, role, (now+i-1)*1000, content))
        db.commit()
    finally:
        db.close()
