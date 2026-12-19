use super::*;
use crate::work::Actor;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Action {
    /// 创建空的本地包目录
    Init {
        path: PathBuf,
    },
    /// 校验草稿
    Validate {
        path: PathBuf,
    },
    /// 登记本地目录并首次启用
    Add {
        #[arg(long)]
        link: bool,
        path: PathBuf,
    },
    List,
    /// 按当前有效资源同步本项目的原生 Skill
    Sync,
    Show {
        name: String,
    },
    /// 对比当前目录和上次登记的指纹
    Diff {
        name: String,
    },
    /// 校验资源并同步原生 Skill 链接
    Refresh {
        name: String,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    /// 解除登记，保留源目录和工作历史
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
pub enum Browse {
    /// 展示选中来源、路径及被覆盖的候选
    Explain {
        reference: String,
    },
    List(service::Filter),
    Show {
        reference: String,
        #[arg(long)]
        revision: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum PlaybookBrowse {
    /// 将用户级方法复制到当前项目
    Customize { reference: String },
    /// 对比用户和项目版本
    Diff { reference: String },
    /// 提升为用户级方法，覆盖已有定义需提供原内容哈希
    Promote {
        reference: String,
        #[arg(long)]
        expected: Option<String>,
    },
    #[command(flatten)]
    Common(Browse),
    /// 查询方法摘要、节点和引用
    Outline {
        reference: String,
        #[arg(long)]
        revision: Option<String>,
    },
    /// 读取指定标题或编号的节点
    Node {
        reference: String,
        node: String,
        #[arg(long)]
        revision: Option<String>,
    },
}

fn display(pack: &Installed) {
    let meta = &pack.catalog.meta;
    println!(
        "{} @ {} · {} · {} · {}",
        meta.name,
        meta.version,
        if pack.enabled { "启用" } else { "停用" },
        &pack.revision[..pack.revision.len().min(12)],
        pack.path.display()
    );
}

pub fn manage(
    store: &mut crate::store::Store,
    actor: Option<&Actor>,
    action: Action,
    local: bool,
) -> Result<()> {
    use Action::*;
    let db = store.catalog().0;
    if local {
        ensure!(!crate::store::scope(db)?.user(), "需要当前项目");
    }
    if !matches!(action, List | Show { .. } | Diff { .. } | Validate { .. }) {
        if let Some(actor) = actor {
            actor.authorize("user", None)?;
        } else {
            ensure!(matches!(action, Add { .. }), "资源包变更需要 --as user");
        }
        ensure!(
            std::env::var_os("ORCH_TICKET").is_none(),
            "托管进程不能修改 Pack"
        );
    }
    match action {
        Init { path } => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .context("缺少包名")?;
            valid(name)?;
            fs::create_dir(&path)?;
            fs::write(
                path.join("pack.toml"),
                format!("[pack]\nname = \"{name}\"\nversion = \"0.1.0\"\nschema = 1\n"),
            )?;
            for dir in ["roles", "playbooks", "skills", "policies", "lints"] {
                fs::create_dir(path.join(dir))?;
            }
            println!("请添加角色、方法、技能、规则或限制后导入");
        }
        Validate { path } => {
            let c = load(&path)?;
            resolver::validate(db, &c)?;
            println!("{} · {} 项资源，校验通过", c.meta.name, c.entries.len());
        }
        Add { path, .. } => {
            let path = path.canonicalize()?;
            let c = load(&path)?;
            resolver::validate(db, &c)?;
            let own = if crate::store::scope(db)?.user() {
                resolver::USER
            } else {
                resolver::PROJECT
            };
            ensure!(
                !resolver::sources(db)?
                    .iter()
                    .any(|p| p.scope == own && p.name == c.meta.name && p.path != path),
                "作用域内 Pack 重名"
            );
            repository::add(db, &path, &c)?;
            display(&installed(db, &c.meta.name)?);
        }
        List => {
            for source in resolver::sources(db)? {
                if local && source.scope != resolver::PROJECT {
                    continue;
                }
                println!(
                    "{} @ {} · {} · {} · {} · {}",
                    source.name,
                    source.version,
                    source.scope,
                    if source.enabled { "启用" } else { "停用" },
                    if source.automatic {
                        "自动发现"
                    } else {
                        &source.revision[..source.revision.len().min(12)]
                    },
                    source.path.display()
                );
            }
        }
        Sync => {
            ensure!(!crate::store::scope(db)?.user(), "请在目标项目内同步 Skill");
            hosts::sync(db.unchecked_transaction()?)?;
        }
        Show { name } => {
            let (requested, plain) = resolver::split(&name)?;
            let mut found = false;
            for source in resolver::sources(db)?.into_iter().filter(|s| {
                s.name == plain
                    && (!local || s.scope == resolver::PROJECT)
                    && requested.is_none_or(|r| r == s.scope)
            }) {
                found = true;
                println!(
                    "{}:{} · {}",
                    source.scope,
                    source.name,
                    source.path.display()
                );
                for key in source.catalog(None)?.entries.keys() {
                    println!("  {key}");
                }
            }
            ensure!(found, "找不到资源包 {name}");
        }
        Diff { ref name } | Refresh { ref name } => {
            let old = installed(db, name)?;
            let new = load_kind(&old.path, None)?;
            resolver::validate(db, &new)?;
            ensure!(&new.meta.name == name, "包名已变化，请另行导入");
            let baseline = if old.catalog.indexed {
                old.catalog.clone()
            } else {
                repository::fingerprints(&old.catalog)
            };
            let latest = repository::fingerprints(&new);
            let body = serde_json::to_string(&latest)?;
            let revision = hash(&body);
            if revision == old.revision {
                println!("无变化");
            } else {
                println!(
                    "{} @ {} → {} · {}",
                    name,
                    old.catalog.meta.version,
                    new.meta.version,
                    &revision[..12]
                );
                for (key, value) in &latest.entries {
                    match baseline.entries.get(key) {
                        None => println!("+ {key}"),
                        Some(previous) if previous != value => println!("~ {key}"),
                        _ => {}
                    }
                }
                for key in old
                    .catalog
                    .entries
                    .keys()
                    .filter(|k| !new.entries.contains_key(*k))
                {
                    println!("- {key}");
                }
            }
            if matches!(action, Refresh { .. }) {
                repository::refresh(db, name, &old, &revision, &body)?;
                println!("刷新成功");
            }
        }
        Enable { ref name } | Disable { ref name } => {
            let enabled = matches!(action, Enable { .. });
            let pack = repository::set_enabled(db, name, enabled)?;
            display(&pack);
        }
        Remove { name } => {
            repository::remove(db, &name)?;
            println!("已解除登记 {name}");
        }
    }
    Ok(())
}

pub fn browse(catalog: CatalogReader<'_>, kind: &str, action: Browse) -> Result<()> {
    let db = catalog.0;
    match action {
        Browse::Explain { reference } => println!(
            "{}",
            serde_json::to_string_pretty(&resolver::explain(db, kind, &reference)?)?
        ),
        Browse::List(filter) => {
            let keyword = filter.filter.unwrap_or_default().to_lowercase();
            for item in service::Index::default()
                .list(catalog, kind)?
                .into_iter()
                .filter(|item| {
                    filter
                        .pack
                        .as_ref()
                        .is_none_or(|pack| item.id.starts_with(&format!("{pack}/")))
                })
                .filter(|item| {
                    format!("{} {} {}", item.id, item.title, item.description)
                        .to_lowercase()
                        .contains(&keyword)
                })
                .skip(filter.offset.unwrap_or(0))
                .take(filter.limit.unwrap_or(usize::MAX))
            {
                println!(
                    "{} @ {} · {} · {} · {}",
                    item.id, item.pack_version, item.source, item.title, item.description
                );
            }
        }
        Browse::Show {
            reference,
            revision,
        } => print!(
            "{}",
            service::read(db, kind, &reference, revision.as_deref())?.content
        ),
    }
    Ok(())
}

pub fn playbook(
    catalog: CatalogReader<'_>,
    action: PlaybookBrowse,
    actor: Option<&Actor>,
) -> Result<()> {
    let (reference, revision, node) = match action {
        PlaybookBrowse::Customize { reference } => {
            return super::edit::copy(catalog.0, actor, &reference, false, None);
        }
        PlaybookBrowse::Promote {
            reference,
            expected,
        } => return super::edit::copy(catalog.0, actor, &reference, true, expected),
        PlaybookBrowse::Diff { reference } => return super::edit::diff(catalog.0, &reference),
        PlaybookBrowse::Common(action) => return browse(catalog, "playbook", action),
        PlaybookBrowse::Outline {
            reference,
            revision,
        } => (reference, revision, None),
        PlaybookBrowse::Node {
            reference,
            revision,
            node,
        } => (reference, revision, Some(node)),
    };
    let outline = service::outline(catalog.0, &reference, revision.as_deref(), node.as_deref())?;
    println!("{}", serde_json::to_string_pretty(&outline)?);
    Ok(())
}
