//! User database schema. Each connection exposes a single project's legacy
//! table interface. The view predicates and write triggers use the same fixed ID.
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use std::path::Path;

const TABLES: &[(&str, &str)] = &[
    (
        "events",
        "id INTEGER,stamp TEXT DEFAULT CURRENT_TIMESTAMP,actor TEXT NOT NULL,action TEXT NOT NULL,target INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(project_id,id)",
    ),
    (
        "goal_view_v1",
        "target INTEGER,last_id INTEGER NOT NULL,state TEXT NOT NULL,PRIMARY KEY(project_id,target)",
    ),
    (
        "deliveries",
        "id INTEGER,message TEXT,target INTEGER NOT NULL,event INTEGER,delivered INTEGER DEFAULT 0,PRIMARY KEY(project_id,id)",
    ),
    (
        "herdr_space",
        "project INTEGER,space TEXT NOT NULL,PRIMARY KEY(project_id,project)",
    ),
    (
        "herdr_tabs",
        "owner TEXT,tab TEXT NOT NULL,PRIMARY KEY(project_id,owner),UNIQUE(project_id,tab)",
    ),
    (
        "launches",
        "target INTEGER,ticket TEXT UNIQUE NOT NULL,core TEXT,host TEXT,role TEXT,actor TEXT,PRIMARY KEY(project_id,target)",
    ),
    (
        "launch_roles",
        "ticket TEXT,snapshot TEXT,PRIMARY KEY(project_id,ticket)",
    ),
    (
        "packs",
        "name TEXT,path TEXT NOT NULL,enabled INTEGER NOT NULL,revision TEXT NOT NULL,catalog TEXT NOT NULL,PRIMARY KEY(project_id,name),UNIQUE(project_id,path)",
    ),
    (
        "pack_versions",
        "name TEXT,revision TEXT,snapshot TEXT,PRIMARY KEY(project_id,name,revision)",
    ),
    (
        "project_hosts",
        "host TEXT,root TEXT NOT NULL,PRIMARY KEY(project_id,host)",
    ),
    (
        "managed_skills",
        "destination TEXT,source TEXT,pack TEXT,PRIMARY KEY(project_id,destination)",
    ),
    (
        "project_rules",
        "kind TEXT,reference TEXT,root TEXT,snapshot TEXT,PRIMARY KEY(project_id,kind,reference)",
    ),
    (
        "external_workspaces",
        "goal INTEGER,terminal TEXT,cwd TEXT,PRIMARY KEY(project_id,goal)",
    ),
    (
        "workspaces",
        "id INTEGER,goal INTEGER,sequence INTEGER,claim INTEGER,manifest TEXT,cleaned INTEGER DEFAULT 0,PRIMARY KEY(project_id,id),UNIQUE(project_id,goal,sequence)",
    ),
    (
        "run_terminals",
        "ticket TEXT,binding TEXT,PRIMARY KEY(project_id,ticket)",
    ),
    (
        "workspace_runs",
        "workspace INTEGER,sequence INTEGER,ticket TEXT UNIQUE,host TEXT,profile TEXT,config TEXT,prepared TEXT,created_at TEXT DEFAULT CURRENT_TIMESTAMP,state TEXT DEFAULT 'reserved',PRIMARY KEY(project_id,workspace,sequence)",
    ),
];

pub fn binding_goal(home: &Path, project: i64, target: i64) -> Result<crate::work::Goal> {
    // Check the indexed projection before constructing any project views.
    // The tool also validates the binding again against its own snapshot.
    let db = rusqlite::Connection::open_with_flags(
        home.join("orchestrator.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let state: String = db.query_row(
        "SELECT state FROM scoped_goal_view_v1 WHERE project_id=? AND target=?",
        [project, target],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&state)?)
}

pub fn setup(db: &mut Connection) -> Result<()> {
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    ensure!(version <= 3, "用户工作库版本过新");
    if version == 3 {
        ensure!(db.table_exists(None, "projects")?, "工作库格式无效");
        return Ok(());
    }
    ensure!(
        !db.table_exists(None, "events")?,
        "请使用 project import 导入旧工作库"
    );
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS projects(
        id INTEGER PRIMARY KEY,name TEXT NOT NULL,root TEXT UNIQUE NOT NULL,
        imported_from TEXT UNIQUE,created_at TEXT DEFAULT CURRENT_TIMESTAMP);",
    )?;
    for (name, columns) in TABLES {
        tx.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS scoped_{name}(project_id INTEGER NOT NULL,{columns});"
        ))?;
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS event_targets ON scoped_events(project_id,target,id);
      CREATE INDEX IF NOT EXISTS view_offset ON scoped_goal_view_v1(project_id,last_id);
      CREATE INDEX IF NOT EXISTS pending_delivery ON scoped_deliveries(project_id,target,id) WHERE delivered=0;
      CREATE TABLE IF NOT EXISTS delivery_sequence(project_id INTEGER PRIMARY KEY, last_id INTEGER NOT NULL);
      INSERT OR IGNORE INTO delivery_sequence SELECT project_id,max(id) FROM scoped_deliveries GROUP BY project_id;
      CREATE TRIGGER IF NOT EXISTS advance_delivery AFTER INSERT ON scoped_deliveries BEGIN
          INSERT INTO delivery_sequence VALUES(new.project_id,new.id)
          ON CONFLICT(project_id) DO UPDATE SET last_id=max(last_id,new.id);
      END;
      CREATE TRIGGER IF NOT EXISTS release_role AFTER DELETE ON scoped_launches BEGIN
          DELETE FROM scoped_launch_roles WHERE project_id=old.project_id AND ticket=old.ticket;
      END;
      CREATE INDEX IF NOT EXISTS goal_children ON scoped_goal_view_v1(project_id,json_extract(state,'$.parent'));
      CREATE TABLE IF NOT EXISTS operation_receipts(
          project_id INTEGER NOT NULL, caller TEXT NOT NULL, operation_id TEXT NOT NULL,
          request_hash TEXT NOT NULL, result TEXT NOT NULL,
          PRIMARY KEY(project_id,caller,operation_id));
      PRAGMA user_version=3;")?;
    tx.commit()?;
    Ok(())
}

fn columns(db: &Connection, name: &str) -> Result<Vec<(String, bool, Option<String>)>> {
    let mut stmt = db.prepare(
        "SELECT name,pk>0,dflt_value FROM pragma_table_info(?)
         WHERE name<>'project_id' ORDER BY cid",
    )?;
    Ok(stmt
        .query_map([format!("scoped_{name}")], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn bind(db: &Connection, id: i64, home: Option<&Path>, root: Option<&Path>) -> Result<()> {
    db.execute_batch("CREATE TEMP TABLE selection(id INTEGER,home TEXT,root TEXT);")?;
    db.execute(
        "INSERT INTO selection VALUES(?,?,?)",
        (
            id,
            home.map(|p| p.to_str().context("用户目录编码无效"))
                .transpose()?,
            root.and_then(Path::to_str),
        ),
    )?;
    for (name, _) in TABLES {
        let fields = columns(db, name)?;
        let mut keys = vec![format!("project_id={id}")];
        let mut values = vec![id.to_string()];
        let mut updates = vec![];
        let mut names = vec![];
        for (field, key, default) in fields {
            if key {
                keys.push(format!("{field}=old.{field}"));
            }
            // Notifications are deleted on completion. Never recycle an ID still in a delivery batch.
            let value = if field == "id" && *name == "deliveries" {
                format!(
                    "coalesce(new.id,(SELECT last_id+1 FROM delivery_sequence WHERE project_id={id}),1)"
                )
            } else if field == "id" {
                format!(
                    "coalesce(new.id,(SELECT coalesce(max(id),0)+1 FROM scoped_{name} WHERE project_id={id}))"
                )
            } else if let Some(default) = default {
                format!("coalesce(new.{field},{default})")
            } else {
                format!("new.{field}")
            };
            values.push(value);
            updates.push(format!("{field}=new.{field}"));
            names.push(field);
        }
        let columns = names.join(",");
        let values = values.join(",");
        let updates = updates.join(",");
        let keys = keys.join(" AND ");
        // Only static schema identifiers and a validated integer enter SQL.
        db.execute_batch(&format!("
            CREATE TEMP VIEW {name} AS SELECT {columns} FROM main.scoped_{name} WHERE project_id={id};
            CREATE TEMP TRIGGER add_{name} INSTEAD OF INSERT ON {name} BEGIN
                INSERT INTO scoped_{name}(project_id,{columns}) VALUES({values});
            END;
            CREATE TEMP TRIGGER change_{name} INSTEAD OF UPDATE ON {name} BEGIN
                UPDATE scoped_{name} SET {updates} WHERE {keys};
            END;
            CREATE TEMP TRIGGER remove_{name} INSTEAD OF DELETE ON {name} BEGIN
                DELETE FROM scoped_{name} WHERE {keys};
            END;"))?;
    }
    Ok(())
}

pub fn import(db: &Connection, id: i64, path: &Path) -> Result<()> {
    ensure!(path.is_file(), "旧工作库不存在");
    let source = path.canonicalize()?;
    db.execute(
        "ATTACH DATABASE ? AS legacy",
        [source.to_str().context("路径编码无效")?],
    )?;
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM legacy.sqlite_schema WHERE name='projects')",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "只支持单项目旧库"
    );
    ensure!(
        db.query_row("PRAGMA legacy.quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "旧库完整性检查失败"
    );
    let has_events: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM legacy.sqlite_schema WHERE name='events' AND type='table')",
        [],
        |row| row.get(0),
    )?;
    ensure!(has_events, "未找到工作事件");
    for (name, _) in TABLES {
        if *name == "goal_view_v1" {
            continue;
        }
        let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?, 'legacy')")?;
        let old = stmt
            .query_map([name], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if old.is_empty() {
            continue;
        }
        if *name == "launches" {
            ensure!(
                db.query_row("SELECT count(*) FROM legacy.launches", [], |r| r
                    .get::<_, i64>(0))?
                    == 0,
                "请先在旧库完成待确认的启动"
            );
        }
        let fields = columns(db, name)?
            .into_iter()
            .map(|c| c.0)
            .filter(|c| old.contains(c))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "INSERT INTO scoped_{name}(project_id,{fields})
             SELECT ?,{fields} FROM legacy.{name}"
        );
        db.execute(&sql, [id])
            .with_context(|| format!("导入 {name} 失败"))?;
    }
    db.execute(
        "UPDATE projects SET imported_from=? WHERE id=?",
        (source.to_str(), id),
    )?;
    Ok(())
}
