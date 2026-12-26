use super::{
    CatalogReader, Inspection, Kind, Resource, ResourceRef, Summary, compiler, hash, resolver,
};
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;

use std::collections::BTreeMap;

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

    pub fn section(&mut self, kind: Kind, resource: &Resource, selector: &str) -> Result<String> {
        let (pack, key) = key(kind.as_str(), &resource.reference)?;
        let document = self.document(pack, &key, &resource.content)?;
        let selected = &document.sections[select(document, selector)?];
        Ok(format!(
            "## {}\n\n{}",
            selected.title,
            resource.content[selected.range.clone()].trim()
        ))
    }
}

impl CatalogReader<'_> {
    pub fn discover(self, kind: Kind, index: &mut Index) -> Result<Vec<Summary>> {
        let mut items = Vec::new();
        let sources = resolver::sources(self.0)?;
        for (id, (source, raw)) in resolver::effective(&sources, kind.as_str())? {
            let (pack, key) = key(kind.as_str(), &id)?;
            let document = index.document(pack, &key, &raw)?;
            items.push(Summary {
                kind,
                id,
                source: source.scope.into(),
                title: document.title.clone(),
                description: document.description.clone(),
                pack_version: source.version,
            });
        }
        Ok(items)
    }

    pub fn resolve(self, reference: ResourceRef<'_>) -> Result<Resource> {
        read(self.0, reference, None)
    }

    // Legacy launch plans may carry a free-form role label instead of a resource ID.
    pub fn launch_role(self, role: &str) -> Result<Option<Resource>> {
        if role.contains('/') {
            return self.resolve(Kind::Role.reference(role)).map(Some);
        }
        Ok(None)
    }

    pub fn inspect(self, kind: Kind, ids: &[String], index: &mut Index) -> Result<Vec<Inspection>> {
        ensure!(!ids.is_empty(), "请指定至少一项资源");
        let sources = resolver::sources(self.0)?;
        let mut items = Vec::new();
        for id in ids {
            let (pack, key) = key(kind.as_str(), id)?;
            let resource = read_from(self.0, &sources, kind.reference(id), None)?;
            let document = index.document(pack, &key, &resource.content)?;
            items.push(Inspection {
                summary: Summary {
                    kind,
                    id: resource.reference,
                    source: resource.source.context("缺少资源来源")?,
                    pack_version: resource.pack_version,
                    title: document.title.clone(),
                    description: document.description.clone(),
                },
                sections: document.sections.iter().map(|s| s.title.clone()).collect(),
            });
        }
        Ok(items)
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

pub(super) fn read(
    db: &Connection,
    reference: ResourceRef<'_>,
    revision: Option<&str>,
) -> Result<Resource> {
    read_from(db, &resolver::sources(db)?, reference, revision)
}

pub(super) fn read_from(
    db: &Connection,
    sources: &[resolver::Source],
    reference: ResourceRef<'_>,
    revision: Option<&str>,
) -> Result<Resource> {
    let ResourceRef { kind, id } = reference;
    let (source, pack_version, content) =
        resolver::resolve(db, sources, kind.as_str(), id, revision)?;
    if kind == Kind::Strategy {
        compiler::parse(&format!("strategy/{id}"), &content)?;
    }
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
    let resource = read(db, Kind::Playbook.reference(id), revision)?;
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
