//! SQLite persistence (bundled rusqlite, WAL). Tables: projects, chats, messages (role user/assistant/
//! tool/event, JSON meta), files + chunks (RAG index with optional f32 embedding blobs), stats (tok/s).

use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

use crate::state::{new_id, now_ms};

pub struct Db(pub Mutex<Connection>);

/// Column list matching `Db::row_chat`.
const CHAT_COLS: &str = "id,project_id,title,created,updated,ctx_limit,ctx_used,summary,pinned,assistant_id";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub instructions: String,
    pub created: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chat {
    pub id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub created: i64,
    pub updated: i64,
    pub ctx_limit: u32,
    pub ctx_used: u32,
    pub summary: String,
    pub pinned: bool,
    /// The saved assistant (Settings → Assistants) this chat talks to; None = the default one.
    #[serde(default)]
    pub assistant_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub chat_id: String,
    pub seq: i64,
    /// user | assistant | tool | event
    pub role: String,
    pub content: String,
    pub reasoning: String,
    pub meta: Value,
    pub compressed: bool,
    pub created: i64,
}

impl Db {
    /// Grows with every change to the database (the web page asks for a chat again when it did).
    pub fn changes(&self) -> u64 {
        self.0.lock().total_changes()
    }

    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        // Several connections setting up the same database at once (the tests, each with its own AppState)
        // can get SQLITE_BUSY right away – switching a new file to WAL, or a lock upgrade SQLite refuses
        // instead of waiting (deadlock avoidance) – so the setup is retried for a while.
        let mut tries = 0;
        loop {
            match Self::setup(&c) {
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if tries < 100
                        && matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) =>
                {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                r => break r?,
            }
        }
        Ok(Db(Mutex::new(c)))
    }

    fn setup(c: &Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            r#"
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS projects(
                id TEXT PRIMARY KEY, name TEXT NOT NULL, folder TEXT NOT NULL,
                instructions TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS chats(
                id TEXT PRIMARY KEY, project_id TEXT, title TEXT NOT NULL,
                created INTEGER NOT NULL, updated INTEGER NOT NULL,
                ctx_limit INTEGER NOT NULL DEFAULT 0, ctx_used INTEGER NOT NULL DEFAULT 0,
                summary TEXT NOT NULL DEFAULT '', pinned INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS messages(
                id TEXT PRIMARY KEY, chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
                seq INTEGER NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL DEFAULT '',
                reasoning TEXT NOT NULL DEFAULT '', meta TEXT NOT NULL DEFAULT '{}',
                compressed INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS idx_msg_chat ON messages(chat_id, seq);
            CREATE TABLE IF NOT EXISTS files(
                project_id TEXT NOT NULL, path TEXT NOT NULL, mtime INTEGER NOT NULL, size INTEGER NOT NULL,
                PRIMARY KEY(project_id, path));
            CREATE TABLE IF NOT EXISTS chunks(
                id INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL, path TEXT NOT NULL,
                idx INTEGER NOT NULL, line_start INTEGER NOT NULL, line_end INTEGER NOT NULL,
                text TEXT NOT NULL, emb BLOB);
            CREATE INDEX IF NOT EXISTS idx_chunk_proj ON chunks(project_id, path);
            CREATE TABLE IF NOT EXISTS notes(
                project_id TEXT NOT NULL, path TEXT NOT NULL, size INTEGER NOT NULL, text TEXT NOT NULL,
                PRIMARY KEY(project_id, path));
            CREATE TABLE IF NOT EXISTS stats(
                id INTEGER PRIMARY KEY AUTOINCREMENT, model TEXT NOT NULL, tps REAL NOT NULL,
                tokens INTEGER NOT NULL, created INTEGER NOT NULL);
            "#,
        )?;
        // 0.19: chats remember their assistant
        // 1.8 cuts code at functions: files indexed before are cut again at the project's next message
        if c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? < 1 {
            c.execute_batch("UPDATE files SET mtime=-1; PRAGMA user_version=1;")?;
        }
        if !c.prepare("SELECT 1 FROM pragma_table_info('chats') WHERE name='assistant_id'")?.exists([])? {
            match c.execute("ALTER TABLE chats ADD COLUMN assistant_id TEXT", []) {
                // another connection added it between the check and here (two opens at once: tests in parallel)
                Err(e) if e.to_string().contains("duplicate column name") => {}
                r => {
                    r?;
                }
            }
        }
        // progress cards left "running" by a previous session were interrupted
        c.execute(
            "UPDATE messages SET meta=REPLACE(meta,'\"state\":\"running\"','\"state\":\"cancelled\"') WHERE role='event' AND meta LIKE '%\"state\":\"running\"%'",
            [],
        )?;
        Ok(())
    }

    // ---------- projects ----------
    pub fn create_project(&self, name: &str, folder: &str) -> Result<Project> {
        let p = Project { id: new_id(), name: name.into(), folder: folder.into(), instructions: String::new(), created: now_ms() };
        self.0.lock().execute(
            "INSERT INTO projects(id,name,folder,instructions,created) VALUES(?1,?2,?3,?4,?5)",
            params![p.id, p.name, p.folder, p.instructions, p.created],
        )?;
        Ok(p)
    }

    fn row_project(r: &rusqlite::Row) -> rusqlite::Result<Project> {
        Ok(Project { id: r.get(0)?, name: r.get(1)?, folder: r.get(2)?, instructions: r.get(3)?, created: r.get(4)? })
    }

    pub fn projects(&self) -> Result<Vec<Project>> {
        let c = self.0.lock();
        let mut st = c.prepare("SELECT id,name,folder,instructions,created FROM projects ORDER BY created DESC")?;
        let rows = st.query_map([], Self::row_project)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn project(&self, id: &str) -> Result<Option<Project>> {
        Ok(self
            .0
            .lock()
            .query_row("SELECT id,name,folder,instructions,created FROM projects WHERE id=?1", [id], Self::row_project)
            .optional()?)
    }

    /// The project a chat belongs to (None for standalone chats).
    pub fn chat_project(&self, chat: &Chat) -> Result<Option<Project>> {
        match &chat.project_id {
            Some(pid) => self.project(pid),
            None => Ok(None),
        }
    }

    pub fn update_project(&self, id: &str, name: &str, instructions: &str) -> Result<()> {
        self.0.lock().execute("UPDATE projects SET name=?2, instructions=?3 WHERE id=?1", params![id, name, instructions])?;
        Ok(())
    }

    pub fn delete_project(&self, id: &str) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        tx.execute("UPDATE chats SET project_id=NULL WHERE project_id=?1", [id])?; // its chats stay
        tx.execute("DELETE FROM chunks WHERE project_id=?1", [id])?;
        tx.execute("DELETE FROM files WHERE project_id=?1", [id])?;
        tx.execute("DELETE FROM notes WHERE project_id=?1", [id])?;
        tx.execute("DELETE FROM projects WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    // ---------- chats ----------
    pub fn create_chat(&self, project_id: Option<&str>, title: &str) -> Result<Chat> {
        let t = now_ms();
        let chat = Chat {
            id: new_id(),
            project_id: project_id.map(String::from),
            title: title.into(),
            created: t,
            updated: t,
            ctx_limit: 0,
            ctx_used: 0,
            summary: String::new(),
            pinned: false,
            assistant_id: None,
        };
        self.0.lock().execute(
            "INSERT INTO chats(id,project_id,title,created,updated) VALUES(?1,?2,?3,?4,?5)",
            params![chat.id, chat.project_id, chat.title, chat.created, chat.updated],
        )?;
        Ok(chat)
    }

    fn row_chat(r: &rusqlite::Row) -> rusqlite::Result<Chat> {
        Ok(Chat {
            id: r.get(0)?,
            project_id: r.get(1)?,
            title: r.get(2)?,
            created: r.get(3)?,
            updated: r.get(4)?,
            ctx_limit: r.get(5)?,
            ctx_used: r.get(6)?,
            summary: r.get(7)?,
            pinned: r.get::<_, i64>(8)? != 0,
            assistant_id: r.get(9)?,
        })
    }

    /// Standalone chats (`None`) or the chats of one project, pinned first, then most recent.
    /// Every chat, in a project or not (the sidebar's list).
    pub fn all_chats(&self) -> Result<Vec<Chat>> {
        let c = self.0.lock();
        let mut st = c.prepare(&format!("SELECT {CHAT_COLS} FROM chats ORDER BY pinned DESC, updated DESC"))?;
        let rows = st.query_map([], Self::row_chat)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    #[cfg(test)]
    pub fn chats(&self, project_id: Option<&str>) -> Result<Vec<Chat>> {
        let c = self.0.lock();
        // `project_id IS ?1` matches NULL for standalone chats and the id otherwise
        let mut st = c.prepare(&format!("SELECT {CHAT_COLS} FROM chats WHERE project_id IS ?1 ORDER BY pinned DESC, updated DESC"))?;
        let rows = st.query_map([project_id], Self::row_chat)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn chat(&self, id: &str) -> Result<Option<Chat>> {
        Ok(self
            .0
            .lock()
            .query_row(&format!("SELECT {CHAT_COLS} FROM chats WHERE id=?1"), [id], Self::row_chat)
            .optional()?)
    }

    /// Ids of chats whose messages contain `query` (case-insensitive for ASCII), most recent first.
    pub fn search_chats(&self, query: &str) -> Result<Vec<String>> {
        let pattern = format!("%{}%", query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let c = self.0.lock();
        let mut st = c.prepare(
            "SELECT c.id FROM chats c WHERE EXISTS (SELECT 1 FROM messages m WHERE m.chat_id=c.id
               AND m.role IN ('user','assistant') AND m.content LIKE ?1 ESCAPE '\\')
             ORDER BY c.updated DESC LIMIT 200",
        )?;
        let rows = st.query_map([pattern], |r| r.get(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn rename_chat(&self, id: &str, title: &str) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET title=?2 WHERE id=?1", params![id, title])?;
        Ok(())
    }

    pub fn pin_chat(&self, id: &str, pinned: bool) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET pinned=?2 WHERE id=?1", params![id, pinned as i64])?;
        Ok(())
    }

    pub fn set_chat_ctx(&self, id: &str, used: u32) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET ctx_used=?2, updated=?3 WHERE id=?1", params![id, used, now_ms()])?;
        Ok(())
    }

    /// Moves a chat into a project (or out of it with None).
    pub fn set_chat_project(&self, id: &str, project_id: Option<&str>) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET project_id=?2 WHERE id=?1", params![id, project_id])?;
        Ok(())
    }

    pub fn set_chat_assistant(&self, id: &str, assistant_id: Option<&str>) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET assistant_id=?2 WHERE id=?1", params![id, assistant_id])?;
        Ok(())
    }

    pub fn set_chat_limit(&self, id: &str, limit: u32) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET ctx_limit=?2 WHERE id=?1", params![id, limit])?;
        Ok(())
    }

    pub fn set_summary(&self, id: &str, summary: &str) -> Result<()> {
        self.0.lock().execute("UPDATE chats SET summary=?2 WHERE id=?1", params![id, summary])?;
        Ok(())
    }

    pub fn delete_chat(&self, id: &str) -> Result<()> {
        self.0.lock().execute("DELETE FROM chats WHERE id=?1", [id])?;
        Ok(())
    }

    // ---------- messages ----------
    pub fn add_message(&self, chat_id: &str, role: &str, content: &str, reasoning: &str, meta: &Value) -> Result<Message> {
        let c = self.0.lock();
        let seq: i64 = c.query_row("SELECT COALESCE(MAX(seq),0)+1 FROM messages WHERE chat_id=?1", [chat_id], |r| r.get(0))?;
        let m = Message {
            id: new_id(),
            chat_id: chat_id.into(),
            seq,
            role: role.into(),
            content: content.into(),
            reasoning: reasoning.into(),
            meta: meta.clone(),
            compressed: false,
            created: now_ms(),
        };
        c.execute(
            "INSERT INTO messages(id,chat_id,seq,role,content,reasoning,meta,compressed,created) VALUES(?1,?2,?3,?4,?5,?6,?7,0,?8)",
            params![m.id, m.chat_id, m.seq, m.role, m.content, m.reasoning, m.meta.to_string(), m.created],
        )?;
        c.execute("UPDATE chats SET updated=?2 WHERE id=?1", params![chat_id, m.created])?;
        Ok(m)
    }

    pub fn update_message(&self, id: &str, content: &str, reasoning: &str, meta: &Value) -> Result<()> {
        self.0.lock().execute(
            "UPDATE messages SET content=?2, reasoning=?3, meta=?4 WHERE id=?1",
            params![id, content, reasoning, meta.to_string()],
        )?;
        Ok(())
    }

    pub fn messages(&self, chat_id: &str) -> Result<Vec<Message>> {
        let c = self.0.lock();
        let mut st = c.prepare(
            "SELECT id,chat_id,seq,role,content,reasoning,meta,compressed,created FROM messages WHERE chat_id=?1 ORDER BY seq",
        )?;
        let rows = st.query_map([chat_id], |r| {
            let meta: String = r.get(6)?;
            Ok(Message {
                id: r.get(0)?,
                chat_id: r.get(1)?,
                seq: r.get(2)?,
                role: r.get(3)?,
                content: r.get(4)?,
                reasoning: r.get(5)?,
                meta: serde_json::from_str(&meta).unwrap_or(Value::Null),
                compressed: r.get::<_, i64>(7)? != 0,
                created: r.get(8)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Everything before `upto_seq` is covered by the summary now, except the message `keep`.
    pub fn mark_compressed(&self, chat_id: &str, upto_seq: i64, keep: Option<i64>) -> Result<()> {
        self.0.lock().execute(
            "UPDATE messages SET compressed=1 WHERE chat_id=?1 AND seq<?2 AND seq!=?3 AND role!='event'",
            params![chat_id, upto_seq, keep.unwrap_or(-1)],
        )?;
        Ok(())
    }

    pub fn uncompress_from(&self, chat_id: &str, seq: i64) -> Result<()> {
        self.0.lock().execute("UPDATE messages SET compressed=0 WHERE chat_id=?1 AND seq>=?2", params![chat_id, seq])?;
        Ok(())
    }

    /// Delete a message and everything after it (used by edit / regenerate).
    pub fn truncate_from(&self, chat_id: &str, seq: i64) -> Result<()> {
        self.0.lock().execute("DELETE FROM messages WHERE chat_id=?1 AND seq>=?2", params![chat_id, seq])?;
        Ok(())
    }

    /// Deletes one exchange: the user message at `seq` and everything that answered it (assistant
    /// replies, tool calls and results, progress cards) up to the next user message. Tool calls and
    /// their results always go together, so the remaining history stays valid for the chat template.
    /// Returns how many messages were removed.
    pub fn delete_exchange(&self, chat_id: &str, seq: i64) -> Result<usize> {
        let c = self.0.lock();
        let next: Option<i64> = c.query_row(
            "SELECT MIN(seq) FROM messages WHERE chat_id=?1 AND seq>?2 AND role='user'",
            params![chat_id, seq],
            |r| r.get(0),
        )?;
        let n = c.execute(
            "DELETE FROM messages WHERE chat_id=?1 AND seq>=?2 AND seq<?3",
            params![chat_id, seq, next.unwrap_or(i64::MAX)],
        )?;
        Ok(n)
    }

    /// Of these files (data/attachments), the ones no message mentions any more.
    pub fn unused_files(&self, files: Vec<String>) -> Result<Vec<String>> {
        if files.is_empty() {
            return Ok(files);
        }
        let c = self.0.lock();
        let mut st = c.prepare("SELECT meta FROM messages WHERE meta LIKE '%\"file\"%'")?;
        let metas: Vec<String> = st.query_map([], |r| r.get(0))?.filter_map(|r| r.ok()).collect();
        Ok(files.into_iter().filter(|f| !metas.iter().any(|m| m.contains(f.as_str()))).collect())
    }

    // ---------- stats ----------
    pub fn add_stat(&self, model: &str, tps: f64, tokens: u32) -> Result<()> {
        self.0.lock().execute(
            "INSERT INTO stats(model,tps,tokens,created) VALUES(?1,?2,?3,?4)",
            params![model, tps, tokens, now_ms()],
        )?;
        Ok(())
    }

    /// Token-weighted average speed of the last 50 generations of a model.
    pub fn avg_tps(&self, model: &str) -> f64 {
        self.0
            .lock()
            .query_row(
                "SELECT COALESCE(SUM(tps*tokens)/NULLIF(SUM(tokens),0),0) FROM (SELECT tps,tokens FROM stats WHERE model=?1 AND tokens>8 ORDER BY id DESC LIMIT 50)",
                [model],
                |r| r.get(0),
            )
            .unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_an_exchange_takes_its_whole_answer() {
        let dir = std::env::temp_dir().join(format!("lumen-db-test-{}", crate::state::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.db")).unwrap();
        let chat = db.create_chat(None, "t").unwrap();
        let add = |role: &str, text: &str| db.add_message(&chat.id, role, text, "", &serde_json::json!({})).unwrap();
        add("user", "q1");
        add("assistant", "a1");
        let q2 = add("user", "q2");
        add("assistant", ""); // a reply that called tools
        add("tool", "file text");
        add("event", "");
        add("assistant", "a2");
        let q3 = add("user", "q3");
        add("assistant", "a3");
        assert_eq!(db.delete_exchange(&chat.id, q2.seq).unwrap(), 5, "q2, its tool round, the card and a2");
        let left: Vec<String> = db.messages(&chat.id).unwrap().iter().map(|m| m.content.clone()).collect();
        assert_eq!(left, ["q1", "a1", "q3", "a3"]);
        // the last exchange: everything to the end
        assert_eq!(db.delete_exchange(&chat.id, q3.seq).unwrap(), 2);
        assert_eq!(db.messages(&chat.id).unwrap().len(), 2);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Removing a project used to delete its chats, though the button says they stay.
    #[test]
    fn a_removed_project_leaves_its_chats() {
        let dir = std::env::temp_dir().join(format!("lumen-db-test-{}", crate::state::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.db")).unwrap();
        let p = db.create_project("Demo", dir.to_str().unwrap()).unwrap();
        let c = db.create_chat(Some(&p.id), "work").unwrap();
        db.add_message(&c.id, "user", "q", "", &serde_json::json!({"images": [{"name": "a", "file": "a1.png"}]})).unwrap();
        db.delete_project(&p.id).unwrap();
        assert!(db.projects().unwrap().is_empty());
        assert_eq!(db.chat(&c.id).unwrap().unwrap().project_id, None);
        assert_eq!(db.messages(&c.id).unwrap().len(), 1);
        assert_eq!(db.unused_files(vec!["a1.png".into(), "b2.png".into()]).unwrap(), ["b2.png"]);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chat_moves_into_and_out_of_a_project() {
        let dir = std::env::temp_dir().join(format!("lumen-db-test-{}", crate::state::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.db")).unwrap();
        let p = db.create_project("Demo", dir.to_str().unwrap()).unwrap();
        let c = db.create_chat(None, "New chat").unwrap();
        assert!(db.chat_project(&db.chat(&c.id).unwrap().unwrap()).unwrap().is_none());
        db.set_chat_project(&c.id, Some(&p.id)).unwrap();
        let moved = db.chat(&c.id).unwrap().unwrap();
        assert_eq!(db.chat_project(&moved).unwrap().unwrap().id, p.id);
        assert_eq!(db.chats(Some(&p.id)).unwrap().len(), 1);
        assert!(db.chats(None).unwrap().is_empty());
        assert_eq!(db.all_chats().unwrap().len(), 1, "a chat in a project stays in the sidebar");
        db.set_chat_project(&c.id, None).unwrap();
        assert_eq!(db.chats(None).unwrap().len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}
