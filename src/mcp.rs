use std::borrow::Cow;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    ClientNotification, ClientRequest, Implementation, ProtocolVersion, RequestMetaObject,
    ServerCapabilities, ServerConfig, ServerResult,
};
use rmcp::service::{NotificationContext, QuitReason, RequestContext, Service};
use rmcp::transport::stdio;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::model::entry_ids;
use crate::process::ProcessInfo;
use crate::time::now_ms;
use crate::trace::{Trace, TraceRead, TraceWrite};
use crate::{
    Draft, Kind, ListQuery, LoggedRead, ReadKind, ReadSource, Recorded, Scope, ScopeKind,
    SearchQuery, SessionStart, Store, process, project, protocol,
};

type ToolResult = Result<String, String>;

/// The MCP server: one store shared by all tool calls of a session.
#[derive(Clone)]
pub struct Server {
    store: Arc<Mutex<Store>>,
    env_project: Option<String>,
    dir: PathBuf,
    /// Usage log id of this process, set when it starts.
    session: Arc<OnceLock<i64>>,
    /// Whether the client's name and the first tool call are recorded, so
    /// each is written once.
    client_noted: Arc<AtomicBool>,
    call_noted: Arc<AtomicBool>,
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
    Fact,
}

impl From<KindParam> for Kind {
    fn from(kind: KindParam) -> Self {
        match kind {
            KindParam::Decision => Kind::Decision,
            KindParam::Architecture => Kind::Architecture,
            KindParam::Bugfix => Kind::Bugfix,
            KindParam::Note => Kind::Note,
            KindParam::Howto => Kind::Howto,
            KindParam::Fact => Kind::Fact,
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
    /// Words to look for, OR-ed; wrap a phrase in double quotes. Whole words
    /// match as written, without stemming: use the language and word forms
    /// the entries are written in.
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
    /// Only entries carrying every one of these tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Also return superseded and retracted entries.
    #[serde(default)]
    pub include_inactive: bool,
    /// Number of entries, 1 to 200; default 50.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EntryParams {
    /// Entry id from a search card.
    pub id: Option<i64>,
    /// Several entry ids, at most 15, instead of id; returns the entries in
    /// this order.
    pub ids: Option<Vec<i64>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppendParams {
    /// decision, architecture, howto and fact never fade; bugfix and note
    /// fade over about a month. Required unless supersedes is given.
    pub kind: Option<KindParam>,
    /// One line, at most 200 characters. Required unless supersedes is given,
    /// and always for a fact: it states the fact.
    pub summary: Option<String>,
    /// Context, what was tried, why this choice.
    pub body: Option<String>,
    /// At most 6; reuse tags from get_active_tags.
    pub tags: Option<Vec<String>>,
    /// Id of the active entry this one replaces. kind, summary, body and tags
    /// left out are taken from it, so changing one field needs only that
    /// field.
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
            client_noted: Arc::new(AtomicBool::new(false)),
            call_noted: Arc::new(AtomicBool::new(false)),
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
    async fn search_memory(
        &self,
        Parameters(p): Parameters<SearchParams>,
        meta: RequestMetaObject,
    ) -> ToolResult {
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
        let read = LoggedRead {
            query: Some(&query.text),
            project: query.project.as_deref(),
            results: hits.len(),
            hits: &hits,
            ..self.read(&meta, ReadKind::Search)
        };
        let _ = store.record_read(&read, now_ms());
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
    async fn list_memory(
        &self,
        Parameters(p): Parameters<ListParams>,
        meta: RequestMetaObject,
    ) -> ToolResult {
        let scope = Scope::from_parts(p.scope.map(Into::into), p.group).map_err(message)?;
        let query = ListQuery {
            project: self.scoped_project(scope.as_ref(), p.project.as_deref())?,
            scope,
            kind: p.kind.map(Into::into),
            tags: p.tags,
            include_inactive: p.include_inactive,
            limit: p.limit,
        };
        let mut store = self.store()?;
        let overview = store.overview(&query, now_ms()).map_err(message)?;
        let read = LoggedRead {
            project: query.project.as_deref(),
            results: overview.returned,
            ..self.read(&meta, ReadKind::List)
        };
        let _ = store.record_read(&read, now_ms());
        to_json(&overview)
    }

    #[tool(
        description = "Read one entry in full, with its supersede chain and events; ids reads several at once.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_entry(
        &self,
        Parameters(p): Parameters<EntryParams>,
        meta: RequestMetaObject,
    ) -> ToolResult {
        let ids = entry_ids(p.id, p.ids).map_err(message)?;
        let mut store = self.store()?;
        let entries = ids
            .iter()
            .map(|&id| store.get(id))
            .collect::<crate::Result<Vec<_>>>()
            .map_err(message)?;
        let project = self.project(None).ok();
        let read = LoggedRead {
            project: project.as_deref(),
            results: entries.len(),
            hits: &ids,
            ..self.read(&meta, ReadKind::Get)
        };
        let _ = store.record_read(&read, now_ms());
        match p.id {
            Some(_) => to_json(&entries[0]),
            None => to_json(&entries),
        }
    }

    #[tool(
        description = "Record a decision, architecture, fact, bug fix, note or how-to after finishing work. Use supersedes to replace an outdated entry; fields left out are taken from it, except the summary of a fact. Returns the entry without its body; inherited names the fields taken from the old entry.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn append_memory(&self, Parameters(p): Parameters<AppendParams>) -> ToolResult {
        let draft = Draft {
            project: self.project(p.project.as_deref())?,
            group: p.group,
            kind: p.kind.map(Into::into),
            summary: p.summary,
            body: p.body,
            tags: p.tags,
            supersedes: p.supersedes,
        };
        let mut store = self.store()?;
        let (new, inherited) = store.complete(draft).map_err(message)?;
        let id = store.append(&new, now_ms()).map_err(message)?;
        to_json(&Recorded {
            inherited,
            ..Recorded::from(store.get(id).map_err(message)?)
        })
    }

    #[tool(
        description = "Mark an entry as wrong, with the reason. The entry stays readable. Returns the entry without its body.",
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
        to_json(&Recorded::from(store.get(p.id).map_err(message)?))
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

    /// A read of this session for the usage log, with the conversation id
    /// from the tool call's `_meta`; the caller fills in what was read. A
    /// read that cannot be logged still returns its result, so callers drop
    /// the error of `record_read`.
    fn read<'a>(&self, meta: &'a RequestMetaObject, kind: ReadKind) -> LoggedRead<'a> {
        LoggedRead {
            session: self.session.get().copied(),
            source: ReadSource::Mcp,
            kind,
            query: None,
            project: None,
            results: 0,
            hits: &[],
            conversation: conversation(meta),
        }
    }

    /// Writes the session of this process before the client sends anything.
    /// Like every usage log write, a failure is dropped.
    fn start_session(&self, ancestors: &[ProcessInfo]) {
        let launcher = process::launcher(ancestors);
        let project = self.project(None).ok();
        let start = SessionStart {
            project: project.as_deref(),
            launcher: launcher.name,
            launcher_pid: launcher.pid,
            launcher_started_at: launcher.started_at,
        };
        if let Ok(mut store) = self.store()
            && let Ok(id) = store.start_session(&start, now_ms())
        {
            let _ = self.session.set(id);
        }
    }

    /// Records what a request tells about the session: the client's name,
    /// from `initialize` or the request's `_meta`, and the first tool call,
    /// whether it succeeds or not.
    fn note_request(&self, request: &ClientRequest, meta: &RequestMetaObject) {
        let Some(&id) = self.session.get() else {
            return;
        };
        let client = match request {
            ClientRequest::InitializeRequest(init) => Some(init.params.client_info.name.clone()),
            _ => meta.client_info().map(|info| info.name),
        };
        if let Some(client) = client
            && !self.client_noted.swap(true, Ordering::Relaxed)
            && let Ok(mut store) = self.store()
        {
            let _ = store.set_session_client(id, &client);
        }
        if matches!(request, ClientRequest::CallToolRequest(_))
            && !self.call_noted.swap(true, Ordering::Relaxed)
            && let Ok(mut store) = self.store()
        {
            let _ = store.set_session_first_call(id, now_ms());
        }
    }

    fn end_session(&self) {
        if let Some(&id) = self.session.get()
            && let Ok(mut store) = self.store()
        {
            let _ = store.end_session(id, now_ms());
        }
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
}

/// `Server` as rmcp runs it: every request is noted in the usage log before
/// it is handled, `initialize` and failing tool calls included.
struct Logged(Server);

impl Service<RoleServer> for Logged {
    async fn handle_request(
        &self,
        request: ClientRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<ServerResult, ErrorData> {
        self.0.note_request(&request, &context.meta);
        self.0.handle_request(request, context).await
    }

    async fn handle_notification(
        &self,
        notification: ClientNotification,
        context: NotificationContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.0.handle_notification(notification, context).await
    }

    fn get_info(&self) -> ServerConfig {
        Service::get_info(&self.0)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Service::supported_protocol_versions(&self.0)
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
    let ancestors = process::ancestors();
    server.start_session(&ancestors);
    let (stdin, stdout) = stdio();
    let (reader, writer): (Reader, Writer) = match &trace {
        Some(trace) => {
            trace.start(&ancestors);
            (
                Box::new(TraceRead::new(stdin, trace.clone())),
                Box::new(TraceWrite::new(stdout, trace.clone())),
            )
        }
        None => (Box::new(stdin), Box::new(stdout)),
    };
    let outcome = tokio::select! {
        started = Logged(server.clone()).serve((reader, writer)) => match started {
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
    if outcome.is_ok() {
        server.end_session();
    }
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

/// `_meta` keys under which clients send their conversation id: OpenCode's
/// and Codex's (whose `sessionId` carries the same value as `threadId`).
const CONVERSATION_KEYS: [&str; 2] = ["ai.opencode/sessionID", "threadId"];

fn conversation(meta: &RequestMetaObject) -> Option<&str> {
    CONVERSATION_KEYS
        .iter()
        .find_map(|key| meta.0.get(*key)?.as_str())
}

fn message(err: impl Display) -> String {
    err.to_string()
}

fn to_json(value: &impl Serialize) -> ToolResult {
    serde_json::to_string(value).map_err(message)
}
