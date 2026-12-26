use super::Catalog;
use anyhow::{Context, Result, ensure};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Deserialize)]
struct Header {
    description: Option<String>,
    title: Option<String>,
}

pub(super) struct Document {
    pub title: String,
    pub description: String,
    pub sections: Vec<Section>,
    pub references: BTreeSet<(usize, String)>,
}

pub(super) struct Section {
    pub title: String,
    pub range: std::ops::Range<usize>,
}

fn target_key(source: &str, url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    if path.starts_with('/') || path.contains(':') || !path.ends_with(".md") {
        return None;
    }
    let (kind, name) = source.split_once('/')?;
    let mut parts = match kind {
        "policy" => vec!["policies"],
        "role" => vec!["roles"],
        "playbook" => vec!["playbooks"],
        "strategy" => vec!["strategies"],
        "skill" => vec!["skills", name],
        _ => return None,
    };
    for item in path.split('/') {
        match item {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(item),
        }
    }
    match parts.as_slice() {
        ["policies", file] => Some(format!("policy/{}", file.strip_suffix(".md")?)),
        ["roles", file] => Some(format!("role/{}", file.strip_suffix(".md")?)),
        ["strategies", file] => Some(format!("strategy/{}", file.strip_suffix(".md")?)),
        ["playbooks", file] => Some(format!("playbook/{}", file.strip_suffix(".md")?)),
        ["skills", skill, "SKILL.md"] => Some(format!("skill/{skill}")),
        _ => None,
    }
}

fn walk<'a>(node: &'a Node, visit: &mut impl FnMut(&'a Node)) {
    visit(node);
    if let Some(children) = node.children() {
        for child in children {
            walk(child, visit);
        }
    }
}

pub(super) fn parse(key: &str, raw: &str) -> Result<Document> {
    if let Some(name) = key.strip_prefix("lint/") {
        let rule = crate::lint::Rule::parse(raw)?;
        return Ok(Document {
            title: name.into(),
            description: rule.description,
            sections: vec![],
            references: BTreeSet::new(),
        });
    }
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    let tree = to_mdast(raw, &options).map_err(|error| anyhow::anyhow!("{error}"))?;
    let blocks = tree.children().context("缺少文档根节点")?;
    let header = match blocks.first() {
        Some(Node::Yaml(yaml)) => serde_yaml_ng::from_str::<Option<Header>>(&yaml.value)
            .context("YAML 元数据无效")?
            .unwrap_or_default(),
        _ if raw.lines().next() == Some("---")
            && raw.lines().nth(1).is_some_and(|line| {
                line.starts_with("description:")
                    || line.starts_with("title:")
                    || line.starts_with("name:")
            }) =>
        {
            anyhow::bail!("YAML 元数据缺少结束标记 ---")
        }
        _ => Header::default(),
    };
    if key.starts_with("policy/") || key.starts_with("strategy/") {
        ensure!(
            blocks
                .iter()
                .any(|node| !matches!(node, Node::Yaml(_) | Node::Heading(_))),
            "规则正文为空"
        );
    }
    let mut definitions = BTreeMap::new();
    walk(&tree, &mut |node| {
        if let Node::Definition(definition) = node {
            definitions
                .entry(&definition.identifier)
                .or_insert(&definition.url);
        }
    });
    let mut title = header.title;
    let mut description = header.description;
    let mut sections = Vec::new();
    let mut references = BTreeSet::new();
    let mut previous = None;
    for block in blocks {
        match block {
            Node::Heading(heading) if heading.depth == 1 && title.is_none() => {
                title = Some(block.to_string());
            }
            Node::Heading(heading) if heading.depth == 2 => {
                let position = block.position().context("缺少标题位置")?;
                if let Some((name, start)) = previous.take() {
                    sections.push(Section {
                        title: name,
                        range: start..position.start.offset,
                    });
                }
                let name = block.to_string();
                ensure!(
                    !name.trim().is_empty(),
                    "第 {} 行的二级标题为空",
                    position.start.line
                );
                previous = Some((name, position.end.offset));
            }
            Node::Paragraph(_) if description.is_none() && previous.is_none() => {
                description = Some(block.to_string().chars().take(120).collect());
            }
            _ => {}
        }
        let ordinal = sections.len() + usize::from(previous.is_some());
        walk(block, &mut |node| {
            let url = match node {
                Node::Link(link) => Some(&link.url),
                Node::LinkReference(link) => definitions.get(&link.identifier).copied(),
                _ => None,
            };
            if let Some(target) = url.and_then(|url| target_key(key, url)) {
                references.insert((ordinal, target));
            }
        });
    }
    if let Some((name, start)) = previous {
        sections.push(Section {
            title: name,
            range: start..raw.len(),
        });
    }
    Ok(Document {
        title: title.unwrap_or_else(|| key.rsplit('/').next().unwrap_or(key).to_owned()),
        description: description
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(240)
            .collect(),
        sections,
        references,
    })
}

pub(super) fn validate(catalog: &Catalog) -> Result<()> {
    for (key, raw) in &catalog.entries {
        if key.starts_with("skill/") {
            continue;
        }
        let document = parse(key, raw).with_context(|| format!("解析 {key} 失败"))?;
        for (_, target) in &document.references {
            ensure!(
                catalog.entries.contains_key(target),
                "{key} 引用了不存在的资源 {target}"
            );
        }
    }
    Ok(())
}
