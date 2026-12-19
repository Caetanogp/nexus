//! The MCP prompts a live session last reported for its project and agent (`code_skills::Source::Mcp`). A new or
//! stopped session's slash menu lists them without starting the person's MCP servers.

use rusqlite::{OptionalExtension as _, params};

use super::{Store, sql};
use crate::Result;
use crate::event::SessionAgent;

impl Store {
    /// Keeps `names` as the project's MCP prompts for `agent`, replacing the last list.
    pub(crate) fn save_mcp_commands(
        &self,
        project_id: &str,
        agent: SessionAgent,
        names: &[String],
        at: i64,
    ) -> Result<()> {
        let names = serde_json::to_string(names).map_err(sql)?;
        self.db
            .execute(
                "insert into mcp_commands (project_id, agent, names, at) values (?1, ?2, ?3, ?4)
                 on conflict (project_id, agent) do update set names = excluded.names, at = excluded.at",
                params![project_id, agent.as_str(), names, at],
            )
            .map(drop)
            .map_err(sql)
    }

    /// The project's last saved MCP prompts for `agent`, or none.
    pub(crate) fn mcp_commands(&self, project_id: &str, agent: SessionAgent) -> Result<Vec<String>> {
        let names: Option<String> = self
            .db
            .prepare_cached("select names from mcp_commands where project_id = ?1 and agent = ?2")
            .map_err(sql)?
            .query_row(params![project_id, agent.as_str()], |row| row.get(0))
            .optional()
            .map_err(sql)?;
        Ok(names
            .and_then(|names| serde_json::from_str(&names).ok())
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_project_and_agent_keeps_only_its_last_list() -> Result<()> {
        let store = Store::in_memory()?;
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        store.save_mcp_commands("p1", SessionAgent::Claude, &names(&["mcp__a__one"]), 1)?;
        store.save_mcp_commands("p1", SessionAgent::Claude, &names(&["mcp__a__two", "mcp__b__x"]), 2)?;
        store.save_mcp_commands("p2", SessionAgent::Claude, &names(&["mcp__c__other"]), 3)?;
        assert_eq!(
            store.mcp_commands("p1", SessionAgent::Claude)?,
            ["mcp__a__two", "mcp__b__x"]
        );
        assert_eq!(store.mcp_commands("p2", SessionAgent::Claude)?, ["mcp__c__other"]);
        assert!(store.mcp_commands("p1", SessionAgent::Codex)?.is_empty());
        Ok(())
    }
}
