use std::fmt::Display;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    Implementation, InitializeRequestParams, InitializeResult, ServerCapabilities, ServerConfig,
};
use rmcp::service::{QuitReason, RequestContext};
use rmcp::transport::stdio;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::time::now_ms;
use crate::trace::{Trace, TraceRead, TraceWrite};
use crate::{
    Kind, ListQuery, LoggedRead, NewEntry, ReadKind, ReadSource, Scope, ScopeKind, SearchQuery,
    Store, process, project, protocol,
};

type ToolResult = Result<String, String>;

/// The MCP server: one store shared by all tool calls of a session.
#[derive(Clone)]
pub struct Server {
    store: Arc<Mutex<Store>>,
    env_project: Option<String>,
    dir: PathBuf,
    /// Usage log id of this session, set on `initialize`.
    session: Arc<OnceLock<i64>>,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum KindParam {
    Decision,
    Architecture,
    Bugfix,
    Note,
    Howto,
}

impl From<KindParam> for Kind {
    fn from(kind: KindParam) -> Self {
        match kind {
            KindParam::Decision => Kind::Decision,
            KindParam::Architecture => Kind::Architecture,
            KindParam::Bugfix => Kind::Bugfix,
            KindParam::Note => Kind::Note,
            KindParam::Howto => Kind::Howto,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ScopeParam {
    Project,
    Group,
    All,
}

impl From<ScopeParam> for ScopeKind {
    fn from(scope: ScopeParam) -> Self {
        match scope {
            ScopeParam::Project => ScopeKind::Project,
            ScopeParam::Group => ScopeKind::Group,
            ScopeParam::All => ScopeKind::All,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchParams {
    /// Words to look for, OR-ed; wrap a phrase in double quotes.
    pub query: String,
    /// project: this project only. group: this project, every project that
    /// shares a group with it, and those groups. all: everything. Default:
    /// group when the project belongs to a group, project otherwise.
    pub scope: Option<ScopeParam>,
    /// Look in this group and its projects.
    pub group: Option<String>,
    /// Override the current project.
    pub project: Option<String>,
    /// Also return superseded and retracted entries.
    #[serde(default)]
    pub include_inactive: bool,
    /// Rank on text alone, ignoring age.
    #[serde(default)]
    pub deep_history: bool,
    /// Number of cards, 1 to 15; default 5.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListParams {
    /// Same meaning as in search_memory.
    pub scope: Option<ScopeParam>,
    /// Same meaning as in search_memory.
    pub group: Option<String>,
    /// Override the current project.
    pub project: Option<String>,
    /// Only entries of this kind.
    pub kind: Option<KindParam>,
    /// Also return superseded and retracted entries.
    #[serde(default)]
    pub include_inactive: bool,
    /// Number of entries, 1 to 200; default 50.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EntryParams {
    /// Entry id from a search card.
    pub id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppendParams {
    /// decision, architecture and howto never fade; bugfix and note fade over about a month.
    pub kind: KindParam,
    /// One line, at most 200 characters.
    pub summary: String,
    /// Context, what was tried, why this choice.
    #[serde(default)]
    pub body: String,
    /// At most 6; reuse tags from get_active_tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Id of the active entry this one replaces.
    pub supersedes: Option<i64>,
    /// Override the current project.
    pub project: Option<String>,
    /// Record the entry for this group instead of the project; the project
    /// must belong to it.
    pub group: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RetractParams {
    /// Id of the active entry that is wrong.
    pub id: i64,
    /// Why the entry is wrong.
    pub reason: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TagsParams {
    /// Same meaning as in search_memory.
    pub scope: Option<ScopeParam>,
    /// Same meaning as in search_memory.
    pub group: Option<String>,
    /// Override the current project.
    pub project: Option<String>,
    /// Number of tags, 1 to 200; default 40.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GroupsParams {
    /// Override the current project.
    pub project: Option<String>,
}

#[tool_router(router = tool_router)]
impl Server {
    /// `env_project` is `MUNIN_PROJECT`; `dir` is where the client started the
    /// server, normally the project the agent works in.
    pub fn new(store: Store, env_project: Option<String>, dir: PathBuf) -> Self {
        Server {
            store: Arc::new(Mutex::new(store)),
            env_project,
            dir,
            session: Arc::new(OnceLock::new()),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Search memory before unfamiliar work. Returns compact cards; read a full entry with get_entry.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn search_memory(&self, Parameters(p): Parameters<SearchParams>) -> ToolResult {
        let scope = Scope::from_parts(p.scope.map(Into::into), p.group).map_err(message)?;
        let query = SearchQuery {
            text: p.query,
            project: self.scoped_project(scope.as_ref(), p.project.as_deref())?,
            scope,
            include_inactive: p.include_inactive,
            deep_history: p.deep_history,
            limit: p.limit,
        };
        let mut store = self.store()?;
        let cards = store.search(&query, now_ms()).map_err(message)?;
        let hits: Vec<i64> = cards.iter().map(|c| c.id).collect();
        self.log_read(
            &mut store,
            ReadKind::Search,
            Some(&query.text),
            query.project.as_deref(),
            hits.len(),
            &hits,
        );
        to_json(&cards)
    }

    #[tool(
        description = "List what memory holds, without a query: decisions, architecture and how-tos first, then bug fixes and notes, newest first. When total exceeds returned, narrow with kind or scope.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_memory(&self, Parameters(p): Parameters<ListParams>) -> ToolResult {
        let scope = Scope::from_parts(p.scope.map(Into::into), p.group).map_err(message)?;
        let query = ListQuery {
            project: self.scoped_project(scope.as_ref(), p.project.as_deref())?,
            scope,
            kind: p.kind.map(Into::into),
            include_inactive: p.include_inactive,
            limit: p.limit,
        };
        let mut store = self.store()?;
        let overview = store.overview(&query, now_ms()).map_err(message)?;
        self.log_read(
            &mut store,
            ReadKind::List,
            None,
            query.project.as_deref(),
            overview.returned,
            &[],
        );
        to_json(&overview)
    }

    #[tool(
        description = "Read one entry in full, with its supersede chain and events.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_entry(&self, Parameters(p): Parameters<EntryParams>) -> ToolResult {
        let mut store = self.store()?;
        let entry = store.get(p.id).map_err(message)?;
        let project = self.project(None).ok();
        self.log_read(
            &mut store,
            ReadKind::Get,
            None,
            project.as_deref(),
            1,
            &[p.id],
        );
        to_json(&entry)
    }

    #[tool(
        description = "Record a decision, architecture fact, bug fix, note or how-to after finishing work. Use supersedes to replace an outdated entry.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn append_memory(&self, Parameters(p): Parameters<AppendParams>) -> ToolResult {
        let new = NewEntry {
            project: self.project(p.project.as_deref())?,
            group: p.group,
            kind: p.kind.into(),
            summary: p.summary,
            body: p.body,
            tags: p.tags,
            supersedes: p.supersedes,
        };
        let mut store = self.store()?;
        let id = store.append(&new, now_ms()).map_err(message)?;
        to_json(&store.get(id).map_err(message)?)
    }

    #[tool(
        description = "Mark an entry as wrong, with the reason. The entry stays readable.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn retract_memory(&self, Parameters(p): Parameters<RetractParams>) -> ToolResult {
        let mut store = self.store()?;
        store.retract(p.id, &p.reason, now_ms()).map_err(message)?;
        to_json(&store.get(p.id).map_err(message)?)
    }

    #[tool(
        description = "List tags in use, most recently used first. Call before append_memory and reuse existing tags.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_active_tags(&self, Parameters(p): Parameters<TagsParams>) -> ToolResult {
        let scope = Scope::from_parts(p.scope.map(Into::into), p.group).map_err(message)?;
        let project = self.scoped_project(scope.as_ref(), p.project.as_deref())?;
        let tags = self
            .store()?
            .tags(project.as_deref(), scope.as_ref(), p.limit, now_ms())
            .map_err(message)?;
        to_json(&tags)
    }

    #[tool(
        description = "List the groups the current project belongs to, with their member projects.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_groups(&self, Parameters(p): Parameters<GroupsParams>) -> ToolResult {
        let project = self.project(p.project.as_deref())?;
        to_json(&self.store()?.groups(Some(&project)).map_err(message)?)
    }
}

impl Server {
    fn project(&self, explicit: Option<&str>) -> Result<String, String> {
        project::resolve(explicit, self.env_project.as_deref(), &self.dir).map_err(message)
    }

    // Scope `all` does not depend on the project; without an explicit one it
    // must work wherever the client started the server.
    fn scoped_project(
        &self,
        scope: Option<&Scope>,
        explicit: Option<&str>,
    ) -> Result<Option<String>, String> {
        if matches!(scope, Some(Scope::All)) && explicit.is_none() {
            return Ok(None);
        }
        self.project(explicit).map(Some)
    }

    /// Records a read in the usage log. A read that cannot be logged still
    /// returns its result, so the error is dropped here.
    fn log_read(
        &self,
        store: &mut Store,
        kind: ReadKind,
        query: Option<&str>,
        project: Option<&str>,
        results: usize,
        hits: &[i64],
    ) {
        let read = LoggedRead {
            session: self.session.get().copied(),
            source: ReadSource::Mcp,
            kind,
            query,
            project,
            results,
            hits,
        };
        let _ = store.record_read(&read, now_ms());
    }

    fn store(&self) -> Result<MutexGuard<'_, Store>, String> {
        let store = self
            .store
            .lock()
            .map_err(|_| "memory store is unavailable after an earlier failure".to_owned())?;
        store.check_schema().map_err(message)?;
        Ok(store)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("munin", env!("CARGO_PKG_VERSION")))
            .with_instructions(protocol::TEXT)
    }

    // The default handshake, plus the start of a session in the usage log.
    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        context.peer.set_peer_info(request.clone());
        let project = self.project(None).ok();
        if let Ok(mut store) = self.store()
            && let Ok(id) = store.start_session(
                Some(&request.client_info.name),
                project.as_deref(),
                now_ms(),
            )
        {
            let _ = self.session.set(id);
        }
        self.negotiate_initialize(&request)
    }
}

/// Serves `server` over stdin and stdout until the client disconnects.
/// With `trace`, every line read and written is traced, and so are the start
/// and the end of the process. Ends on end of input or on SIGTERM, SIGHUP or
/// SIGINT.
pub async fn serve(
    server: Server,
    trace: Option<Arc<Trace>>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Before anything else, so a signal during the handshake ends the process
    // the same way as one later.
    let mut stop = Stop::new()?;
    let (stdin, stdout) = stdio();
    let (reader, writer): (Reader, Writer) = match &trace {
        Some(trace) => {
            trace.start(&process::ancestors());
            (
                Box::new(TraceRead::new(stdin, trace.clone())),
                Box::new(TraceWrite::new(stdout, trace.clone())),
            )
        }
        None => (Box::new(stdin), Box::new(stdout)),
    };
    let outcome = tokio::select! {
        started = server.serve((reader, writer)) => match started {
            Ok(running) => tokio::select! {
                quit = running.waiting() => match quit {
                    Ok(QuitReason::Closed) => Ok("eof".to_owned()),
                    Ok(other) => Ok(format!("{other:?}").to_lowercase()),
                    Err(e) => Err(Box::new(e) as Box<dyn std::error::Error>),
                },
                signal = stop.next() => Ok(signal.to_owned()),
            },
            Err(e) => Err(Box::new(e) as Box<dyn std::error::Error>),
        },
        signal = stop.next() => Ok(signal.to_owned()),
    };
    if let Some(trace) = &trace {
        match &outcome {
            Ok(reason) => trace.end(reason),
            Err(e) => trace.end(&format!("error: {e}")),
        }
    }
    outcome.map(|_| ())
}

type Reader = Box<dyn tokio::io::AsyncRead + Send + Unpin>;
type Writer = Box<dyn tokio::io::AsyncWrite + Send + Unpin>;

/// The signals that end `munin serve` like the end of input does.
struct Stop {
    term: Signal,
    hangup: Signal,
    interrupt: Signal,
}

impl Stop {
    fn new() -> std::io::Result<Self> {
        Ok(Stop {
            term: signal(SignalKind::terminate())?,
            hangup: signal(SignalKind::hangup())?,
            interrupt: signal(SignalKind::interrupt())?,
        })
    }

    async fn next(&mut self) -> &'static str {
        tokio::select! {
            _ = self.term.recv() => "sigterm",
            _ = self.hangup.recv() => "sighup",
            _ = self.interrupt.recv() => "sigint",
        }
    }
}

fn message(err: impl Display) -> String {
    err.to_string()
}

fn to_json(value: &impl Serialize) -> ToolResult {
    serde_json::to_string(value).map_err(message)
}
