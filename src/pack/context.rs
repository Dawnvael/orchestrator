//! One resolution pass for a scoped connection. Persisted rules take precedence.
//! Native Skill bindings are needed only when preparing a host launch.
use super::{ActiveLint, CatalogReader, Kind, ResourceContext, hosts, resolver, service};
use crate::{config::Layers, store};
use anyhow::{Result, ensure};

impl super::Resource {
    pub fn balanced() -> Self {
        let content = include_str!("../../orchestrator-packs/basic/strategies/balanced.md");
        Self {
            reference: "basic/balanced".into(),
            source: Some("builtin".into()),
            pack_version: env!("CARGO_PKG_VERSION").into(),
            revision: None,
            version: super::hash(content),
            content: content.into(),
        }
    }

    pub fn validate_policy(&self) -> Result<()> {
        super::compiler::parse(&format!("policy/{}", self.reference), &self.content)?;
        ensure!(!self.content.trim().is_empty(), "规则正文为空");
        Ok(())
    }
}

impl CatalogReader<'_> {
    pub fn default_strategy(self) -> Result<super::Resource> {
        let layers = Layers::load(&store::scope(self.0)?)?;
        match layers
            .project
            .strategy
            .default
            .or(layers.user.strategy.default)
        {
            Some(id) => self.resolve(Kind::Strategy.reference(&id)),
            None => self.resolve(Kind::Strategy.reference("basic/balanced")),
        }
    }

    pub fn context(self, host: Option<&str>) -> Result<ResourceContext> {
        let mut context = ResourceContext {
            rules: store::pinned_rules(self.0)?,
            ..Default::default()
        };
        let scope = store::scope(self.0)?;
        if scope.home.is_none() {
            return Ok(context);
        }
        let layers = Layers::load(&scope)?;
        let sources = resolver::sources_for(self.0, &scope, &layers)?;
        let read =
            |kind: Kind, id: &str| service::read_from(self.0, &sources, kind.reference(id), None);
        let rules = &mut context.rules;
        let defaults = resolver::default_policies(&sources)?;
        for id in defaults
            .iter()
            .filter(|id| !layers.user.policies.disabled.contains(id))
            .chain(&layers.user.policies.enabled)
            .filter(|id| !layers.project.policies.disabled.contains(id))
            .chain(&layers.project.policies.enabled)
        {
            if !rules.policies.iter().any(|rule| rule.reference == *id) {
                let policy = read(Kind::Policy, id)?;
                policy.validate_policy()?;
                rules.policies.push(policy);
            }
        }

        let Some(root) = scope.root else {
            return Ok(context);
        };
        // User restrictions always resolve from the user layer, even on a name collision.
        for id in &layers.user.lints.enabled {
            let (_, plain) = resolver::split(id)?;
            rules.lints.push(ActiveLint {
                root: root.clone(),
                rule: read(Kind::Lint, &format!("user:{plain}"))?,
            });
        }
        for id in &layers.project.lints.enabled {
            if !rules.lints.iter().any(|lint| lint.rule.reference == *id) {
                rules.lints.push(ActiveLint {
                    root: root.clone(),
                    rule: read(Kind::Lint, id)?,
                });
            }
        }
        if let Some(host) = host {
            hosts::bindings(self.0, host, &root, &sources, &mut context)?;
        }
        Ok(context)
    }
}
