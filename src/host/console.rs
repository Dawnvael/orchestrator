use super::*;
pub struct Console;

impl DeliveryPolicy for Console {
    fn requires_idle(&self) -> bool {
        false
    }

    fn render(&self, _lines: &[String]) -> String {
        // Input here is parsed as commands, including messages from other agents.
        "show".into()
    }
}

impl HostAdapter for Console {
    fn delivery(&self) -> &dyn DeliveryPolicy {
        self
    }

    fn id(&self) -> &'static str {
        "console"
    }
    fn builtin(&self) -> bool {
        true
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn prepare(&self, spec: &AgentSpec, layout: &Layout) -> Result<LaunchPlan> {
        Ok(LaunchPlan::new(spec, layout))
    }
}
