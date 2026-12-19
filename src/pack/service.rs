use super::resource::Resource;
use super::{compiler, hash, resolver};
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;

use std::collections::BTreeMap;

#[derive(Default, clap::Args)]
pub struct Filter {
    #[arg(long)]
    pub pack: Option<String>,
    #[arg(long)]
    pub filter: Option<String>,
    #[arg(long)]
    pub offset: Option<usize>,
    #[arg(long)]
    pub limit: Option<usize>,
}

pub struct Summary {
    pub id: String,
    pub source: String,
    pub title: String,
    pub description: String,
    pub pack_version: String,
}

#[derive(Default)]
pub struct Index {
    documents: BTreeMap<(String, String), (String, compiler::Document)>,
}

fn key<'a>(kind: &str, id: &'a str) -> Result<(&'a str, String)> {
    let (_, plain) = resolver::split(id)?;
    let (pack, name) = plain.split_once('/').context("请使用 包名/资源名")?;
    super::valid(pack)?;
    super::valid(name)?;
    Ok((pack, format!("{kind}/{name}")))
}

impl Index {
    fn document(&mut self, pack: &str, key: &str, raw: &str) -> Result<&compiler::Document> {
        let lookup = (pack.to_owned(), key.to_owned());
        if self
            .documents
            .get(&lookup)
            .is_none_or(|(saved, _)| saved != raw)
        {
            let parsed =
                compiler::parse(key, raw).with_context(|| format!("解析 {pack}/{key} 失败"))?;
            self.documents
                .insert(lookup.clone(), (raw.to_owned(), parsed));
        }
        Ok(&self.documents[&lookup].1)
    }

    pub fn list(&mut self, catalog: super::CatalogReader<'_>, kind: &str) -> Result<Vec<Summary>> {
        let db = catalog.0;
        let mut items = Vec::new();
        for (id, (source, raw)) in resolver::effective(db, kind)? {
            let (pack, key) = key(kind, &id)?;
            let document = self.document(pack, &key, &raw)?;
            items.push(Summary {
                id,
                source: source.scope.into(),
                title: document.title.clone(),
                description: document.description.clone(),
                pack_version: source.version,
            });
        }
        Ok(items)
    }

    pub fn inspect(
        &mut self,
        catalog: super::CatalogReader<'_>,
        kind: &str,
        ids: &[String],
    ) -> Result<String> {
        ensure!(!ids.is_empty(), "请指定至少一项资源");

        let mut output = Vec::new();
        for id in ids {
            let (pack, key) = key(kind, id)?;
            let resource = catalog.resolve(kind, id)?;
            let document = self.document(pack, &key, &resource.content)?;
            let mut lines = vec![format!("## {id} · {}", document.title)];
            if !document.description.is_empty() {
                lines.push(document.description.clone());
            }
            for (index, section) in document.sections.iter().enumerate() {
                lines.push(format!("{}. {}", index + 1, section.title));
            }
            output.push(lines.join("\n"));
        }
        Ok(output.join("\n\n"))
    }

    pub fn markdown(
        &mut self,
        catalog: super::CatalogReader<'_>,
        kind: &str,
        id: &str,
        section: Option<&str>,
    ) -> Result<String> {
        let resource = catalog.resolve(kind, id)?;
        let Some(selector) = section else {
            return Ok(resource.content);
        };
        let (pack, key) = key(kind, id)?;
        let document = self.document(pack, &key, &resource.content)?;
        let index = select(document, selector)?;
        let selected = &document.sections[index];
        Ok(format!(
            "## {}\n\n{}",
            selected.title,
            resource.content[selected.range.clone()].trim()
        ))
    }
}

fn select(document: &compiler::Document, selector: &str) -> Result<usize> {
    if let Ok(number) = selector.parse::<usize>() {
        ensure!(
            number > 0 && number <= document.sections.len(),
            "找不到节点 {selector}"
        );
        return Ok(number - 1);
    }
    let mut indices = document
        .sections
        .iter()
        .enumerate()
        .filter(|(_, section)| section.title == selector);
    let (index, _) = indices
        .next()
        .with_context(|| format!("找不到节点 {selector}"))?;
    ensure!(indices.next().is_none(), "节点名称重复，请使用编号");
    Ok(index)
}

pub fn read(db: &Connection, kind: &str, id: &str, revision: Option<&str>) -> Result<Resource> {
    let (source, pack_version, content) = resolver::resolve(db, kind, id, revision)?;
    Ok(Resource {
        source: Some(source),
        reference: id.to_owned(),
        revision: revision.map(str::to_owned),
        pack_version,
        version: hash(&content),
        content,
    })
}

pub fn outline(
    db: &Connection,
    id: &str,
    revision: Option<&str>,
    node: Option<&str>,
) -> Result<serde_json::Value> {
    use serde_json::json;
    let (pack, key) = key("playbook", id)?;
    let resource = read(db, "playbook", id, revision)?;
    let raw = &resource.content;
    let document = compiler::parse(&key, raw)?;
    let selected = node.map(|value| select(&document, value)).transpose()?;
    let references = |number| {
        document
            .references
            .iter()
            .filter(|(ordinal, _)| *ordinal == number)
            .filter_map(|(_, target)| target.split_once('/'))
            .map(|(kind, item)| json!({"kind":kind,"id":format!("{pack}/{item}")}))
            .collect::<Vec<_>>()
    };
    let mut nodes = Vec::new();
    for (index, section) in document.sections.iter().enumerate() {
        if selected.is_some_and(|chosen| chosen != index) {
            continue;
        }
        let mut entry =
            json!({"number":index+1,"title":section.title,"references":references(index+1)});
        if selected.is_some() {
            entry["body"] = json!(raw[section.range.clone()].trim());
        }
        nodes.push(entry);
    }
    Ok(
        json!({"id":id,"source":resource.source,"title":document.title,"description":document.description,"references":references(0),"nodes":nodes}),
    )
}
