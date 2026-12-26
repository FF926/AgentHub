"""Minimal current-profile stores for the native reply integration test."""

import base64
import json
import os
import sqlite3
import time


def seed_db(root, cli, sid):
    path = root / {"kilo": ".local/share/kilo/kilo.db",
                   "mcode": ".minimax/v2/sqlite/runtime-state.sqlite",
                   "mimo": ".local/share/mimocode/mimocode.db",
                   "hermes": "hermes/state.db" if os.name == "nt" else ".hermes/state.db",
                   "goose": ("Block/goose/data/sessions/sessions.db" if os.name == "nt"
                             else ".local/share/goose/sessions/sessions.db")}[cli]
    path.parent.mkdir(parents=True)
    cwd = str(root / "work")
    now = int(time.time()) - 1
    db = sqlite3.connect(path)
    try:
        if cli == "mcode":
            folder = "2026/01/01/00-00-00-000-session_" + base64.urlsafe_b64encode(sid.encode()).decode().rstrip("=")
            session = root / ".minimax/v2/sessions" / folder
            session.mkdir(parents=True)
            file = session / "messages.jsonl"
            manifest = dict(schemaVersion=1, source="local-runtime", layout="v2-final-dated-session",
                            sessionId=sid, createdAtMs=1767225600000, paths=dict(messages=str(file)))
            (session / "manifest.json").write_text(json.dumps(manifest))
            rows = [dict(message_id="u1", turn_id="t1", message=dict(role="user", content="hello",
                         canonicalTextRange=dict(startOffset=0, endOffset=5))),
                    dict(message_id="a1", turn_id="t1", message=dict(role="assistant", stopReason="stop",
                         content=[dict(type="text", text="world")]))]
            file.write_text("".join(json.dumps(row) + "\n" for row in rows))
            db.execute("CREATE TABLE local_runtime_sessions(session_id TEXT PRIMARY KEY, workspace_dir TEXT,"
                       "title TEXT,history_relative_dir TEXT,created_at_ms INT,status TEXT,session_type TEXT,"
                       "session_kind TEXT,runtime TEXT,archived INT,visibility TEXT,parent_session_id TEXT,columnar_version INT)")
            db.execute("INSERT INTO local_runtime_sessions VALUES(?,?,'demo',?,1767225600000,'idle',"
                       "'root','conversation','pi-agent',0,'visible',NULL,3)", (sid, cwd, folder))
        elif cli == "kilo":
            db.execute("CREATE TABLE session(id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, "
                       "time_updated INT, time_archived INT, revert TEXT, workspace_id TEXT, time_compacting INT)")
            db.execute("CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INT)")
            db.execute("INSERT INTO session VALUES(?,?,NULL,?,NULL,NULL,NULL,NULL)", (sid, cwd, now*1000))
            msg = dict(role="assistant", finish="stop", time=dict(created=now*1000-1000, completed=now*1000))
            db.execute("INSERT INTO message VALUES('msg_final',?,?,?)", (sid, json.dumps(msg), now*1000-1000))
        elif cli == "mimo":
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
