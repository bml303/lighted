//! The MCP interface: lets an AI coding agent see what the editor knows
//! that the files on disk do not. That is what the user is looking at, the
//! changes they have not saved, and the language servers' answers. The
//! agent can already read, search and write files itself, and the file
//! watcher reloads what it writes, so none of that is offered again.
//!
//! - `socket` — each running instance listens on a socket of its own,
//!   readable only by the user, and answers requests on its event loop.
//! - `bridge` — `lighted --mcp`, the MCP server an agent starts: passes
//!   tool calls to the instance that has the agent's project open.
//! - `context` — `lighted --context`: the editor's state in a few lines,
//!   for an agent's prompt (a Claude Code hook prints it).
//! - `tools` — the tools, as the agent is told about them. `app::mcp`
//!   runs them.
//! - `position` — columns in characters, bytes and UTF-16 units.

pub(crate) mod bridge;
pub(crate) mod context;
pub(crate) mod position;
pub(crate) mod socket;
pub(crate) mod tools;
