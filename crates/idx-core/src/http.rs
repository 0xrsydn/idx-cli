use std::time::Duration;

use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Timeouts {
    pub(crate) connect: Duration,
    pub(crate) recv_body: Option<Duration>,
    pub(crate) overall: Duration,
}

impl Timeouts {
    pub(crate) const fn api(overall: Duration) -> Self {
        Self {
            connect: Duration::from_secs(5),
            recv_body: Some(Duration::from_secs(10)),
            overall,
        }
    }

    pub(crate) const DOWNLOAD: Self = Self {
        connect: Duration::from_secs(15),
        recv_body: None,
        overall: Duration::from_secs(600),
    };
}

#[allow(clippy::disallowed_methods)]
pub(crate) fn agent_config(timeouts: Timeouts) -> ConfigBuilder<AgentScope> {
    ureq::Agent::config_builder()
        .timeout_connect(Some(timeouts.connect))
        .timeout_recv_body(timeouts.recv_body)
        .timeout_global(Some(timeouts.overall))
}

pub(crate) fn agent(timeouts: Timeouts) -> ureq::Agent {
    agent_config(timeouts).build().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_carries_a_connect_and_an_overall_deadline() {
        for timeouts in [Timeouts::api(Duration::from_secs(20)), Timeouts::DOWNLOAD] {
            let applied = agent(timeouts).config().timeouts();
            assert_eq!(applied.connect, Some(timeouts.connect));
            assert_eq!(applied.recv_body, timeouts.recv_body);
            assert_eq!(
                applied.global,
                Some(timeouts.overall),
                "a request without an overall deadline can hang a sync or an MCP call forever"
            );
        }
    }

    #[test]
    fn a_tuned_config_keeps_the_deadline() {
        let config = agent_config(Timeouts::api(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build();
        assert_eq!(config.timeouts().global, Some(Duration::from_secs(20)));
    }
}
